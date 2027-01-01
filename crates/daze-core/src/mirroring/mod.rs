//! One-way calendar mirroring: copying events from a source calendar to a destination calendar
//! and keeping the copies synchronized so busy time in one calendar appears in another.
//!
//! Distinct from `mirror.rs` in `daze-app`, which handles encrypted sync serialization of
//! database rows. This module generates mirrored event copies; the rules themselves sync via
//! that layer.
//!
//! - [`copies`] derives the desired destination events from a source event.
//! - [`plan`] reconciles desired copies against existing destination events.
//! - `engine/mirroring.rs` reads calendars, applies plans, and reports wait states.
//! - `google/mirrored.rs` writes copy changes through the Google outbox.
//!
//! # Copy markers
//!
//! Every copy carries a [`Mirror`]: a hash of the rule's random ID and a hash of the source event
//! identifier. Together they also form the copy's deterministic `uid` starting with [`PREFIX`],
//! so multiple devices sharing a rule generate identical IDs for the same copy.
//!
//! The rule ID acts as the secret key: it is stored locally and in encrypted sync records,
//! never written to a calendar or log. External observers cannot forge a valid copy `uid`,
//! because each `uid` ends with an HMAC seal computed from the rule ID.
//!
//! The source hash does not depend on the rule, so that separate rules can recognize each other's
//! copies (see below). Someone who can read the destination and already knows a source event's
//! `uid`, such as a fellow guest, can therefore tell which copy belongs to it.
//!
//! # Trust model
//!
//! Meeting organizers and feed publishers control event `uid`s, and anyone with write access
//! to a calendar can attach arbitrary metadata. Because copies are hidden, silenced, and
//! read-only, an event is treated as a copy only if a local rule verifies its `uid` seal
//! ([`is_copy_of`]) and the event resides in that rule's destination calendar. Any other event
//! bearing a marker is treated as a regular event (including copies on a device that does not
//! have the rule yet or deleted it), though it still keeps its empty alert list.
//!
//! An unverified marker has two effects. It prevents an event from being mirrored again, which
//! stops loops between mutually mirroring rules even when each rule is only known to a different
//! device; at worst, an external sender can suppress mirroring of their own invite. It can also
//! make the event a twin (see below). In a Google calendar, a twin must also have been created by
//! the user's own account, so nobody else who can write to a shared calendar can make one.
//!
//! # Twins: the same event copied by separate rules
//!
//! Two devices can each have a rule of their own for the same calendars, without sharing it. They
//! do not know each other's rule ID, but their copies of one event have the same source hash. Such
//! a copy from another rule is a twin, and the event is copied only once:
//!
//! - A rule that finds a twin at the right times creates nothing and remembers the twin, which is
//!   then hidden and read-only like a copy of its own. The twin keeps the other rule's options.
//! - If both rules created a copy at once, the one whose `uid` sorts last is deleted by its rule.
//! - If the twin disappears or no longer matches the source for [`plan::Settings::patience`], its
//!   rule is probably gone, so this rule replaces it.
//! - Copies that the user kept as regular events also count, but are never hidden or deleted.
//!
//! # Recurring series
//!
//! A recurring source series is mirrored as a single recurring series. Deleted, moved, or
//! modified occurrences are excluded from the series via EXDATEs and mirrored as standalone
//! copies. Mirroring per-occurrence overrides inside Google requires multiple requests that
//! can partially fail, and Google discards overrides whenever the series moves.
//!
//! # Supported destinations
//!
//! Any calendar can be a source, but iCloud calendars cannot be destinations:
//!
//! - EventKit has no hidden metadata field for a marker; URLs are user-visible, editable, and
//!   not guaranteed to round-trip unchanged through iCloud.
//! - EventKit does not expose last-sync timestamps, so an in-flight copy created by another
//!   device cannot be distinguished from a missing one, causing duplicate creation.
//! - Cross-device sync identifies iCloud calendars only by name and color, so a shared
//!   calendar with a matching name could erroneously receive copies.
//!
//! # Multi-device convergence
//!
//! Every device runs mirroring rules independently and may lag on either calendar. A device
//! writes immediately when its desired state changes locally. When the destination changes
//! unexpectedly or contains an unfamiliar copy, the device defers reverting it for
//! [`plan::Settings::patience`] with exponential backoff so fresher devices can converge.

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

use crate::model::{Event, Mirror, MirroringRuleId, OccurrenceKey};

pub mod copies;
pub mod plan;

/// Prefix for all mirrored copy `uid`s.
pub const PREFIX: &str = "mirrored";
const RULE_LENGTH: usize = 16;
const SOURCE_LENGTH: usize = 26;
const SEAL_LENGTH: usize = 26;

/// Encodes bytes using base32hex (`0-9`, `a-v`), the alphabet Google Calendar allows in event IDs.
/// https://developers.google.com/workspace/calendar/api/v3/reference/events/insert
fn base32hex(bytes: &[u8], length: usize) -> String {
    let bit = |at: usize| bytes[at / 8] >> (7 - at % 8) & 1;
    (0..length)
        .map(|at| {
            let digit = (at * 5..at * 5 + 5).fold(0, |digit, at| digit << 1 | bit(at));
            char::from(b"0123456789abcdefghijklmnopqrstuv"[usize::from(digit)])
        })
        .collect()
}

/// Returns the rule-identifying portion of a copy marker.
pub fn rule_tag(rule: &MirroringRuleId) -> String {
    let mut hash = Sha256::new_with_prefix(b"daze mirroring rule v1\0");
    hash.update(rule.as_str());
    base32hex(&hash.finalize(), RULE_LENGTH)
}

/// Computes a domain-separated HMAC-SHA256 digest encoded as base32hex.
fn keyed(rule: &MirroringRuleId, purpose: &str, text: &str, length: usize) -> String {
    // HMAC accepts keys of any length.
    let mut hash = Hmac::<Sha256>::new_from_slice(rule.as_str().as_bytes())
        .unwrap_or_else(|_| unreachable!("HMAC takes any key"));
    hash.update(format!("daze mirroring {purpose} v1\0{text}").as_bytes());
    base32hex(&hash.finalize().into_bytes(), length)
}

/// Builds the marker for a mirrored copy of an event or a single modified occurrence.
pub fn mark(rule: &MirroringRuleId, uid: &str, occurrence: Option<&OccurrenceKey>) -> Mirror {
    let occurrence = occurrence.map(OccurrenceKey::to_string).unwrap_or_default();
    // Occurrence keys never contain ':', so `(occurrence, uid)` pairs are unambiguous.
    let mut hash = Sha256::new_with_prefix(b"daze mirroring source v2\0");
    hash.update(format!("{occurrence}:{uid}"));
    Mirror {
        rule: rule_tag(rule),
        source: base32hex(&hash.finalize(), SOURCE_LENGTH),
    }
}

fn seal(rule: &MirroringRuleId, mark: &Mirror, generation: &str) -> String {
    let text = format!("{}{}{generation}", mark.rule, mark.source);
    keyed(rule, "seal", &text, SEAL_LENGTH)
}

/// Returns the `uid` prefix shared by all copies of a rule.
pub fn uid_prefix(rule_tag: &str) -> String {
    format!("{PREFIX}{rule_tag}")
}

/// Generates a deterministic copy `uid`. Because Google rejects previously deleted event IDs,
/// `generation` increments to find an unused ID.
pub fn uid(rule: &MirroringRuleId, mark: &Mirror, generation: u32) -> String {
    let mut digits = Vec::new();
    let mut rest = generation;
    loop {
        digits.push(char::from(
            b"0123456789abcdefghijklmnopqrstuv"[rest as usize % 32],
        ));
        rest /= 32;
        if rest == 0 {
            break;
        }
    }
    let generation: String = digits.iter().rev().collect();
    let seal = seal(rule, mark, &generation);
    format!("{PREFIX}{}{}{generation}{seal}", mark.rule, mark.source)
}

/// Parses `(marker, seal, generation)` from a copy-formatted `uid`.
fn parts(uid: &str) -> Option<(Mirror, &str, &str)> {
    // Google feeds append "@google.com".
    let name = uid.split('@').next()?;
    let tags = name.strip_prefix(PREFIX)?;
    let is_valid = tags
        .bytes()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'v'));
    let (rule, rest) = tags.split_at_checked(RULE_LENGTH).filter(|_| is_valid)?;
    let (source, rest) = rest.split_at_checked(SOURCE_LENGTH)?;
    // Place the seal last so lexicographical sorting orders lower generations first.
    let (generation, seal) = rest.split_at_checked(rest.len().checked_sub(SEAL_LENGTH)?)?;
    let mark = Mirror {
        rule: rule.to_string(),
        source: source.to_string(),
    };
    (!generation.is_empty()).then_some((mark, seal, generation))
}

/// Extracts the claimed marker from a `uid`. Use [`is_copy_of`] to verify authenticity.
pub fn mark_in(uid: &str) -> Option<Mirror> {
    parts(uid).map(|(mark, _, _)| mark)
}

/// Invitations are never treated as copies even if the sender reuses a known copy `uid`.
fn is_invitation(event: &Event) -> bool {
    event
        .attendees
        .iter()
        .any(|one| one.is_self && !one.is_organizer)
}

/// Returns whether `event` has the form of a copy made by a rule other than `rule`. This cannot be
/// verified, because the other rule's ID is not known here.
pub fn may_be_twin(rule: &MirroringRuleId, event: &Event) -> bool {
    !is_invitation(event)
        && mark_in(&event.uid).is_some_and(|mark| {
            mark.rule != rule_tag(rule) && event.mirror.as_ref().is_none_or(|it| *it == mark)
        })
}

/// Returns whether `event` was created by `rule`. Caller must verify it is in the rule's
/// destination calendar.
pub fn is_copy_of(rule: &MirroringRuleId, event: &Event) -> bool {
    !is_invitation(event)
        && parts(&event.uid).is_some_and(|(mark, sealed, generation)| {
            mark.rule == rule_tag(rule) && sealed == seal(rule, &mark, generation)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_can_be_read_back_from_the_uid_and_names_neither_rule_nor_source() {
        let rule = MirroringRuleId::from("3f0c7f3e-5a57-4a53-8f1c-0f4d6f0f7c11");
        let key: OccurrenceKey = "20270314T130000Z".parse().unwrap();
        let whole = mark(&rule, "dentist@example.com", None);
        let one = mark(&rule, "dentist@example.com", Some(&key));
        assert_ne!(whole, one);
        let other = mark(&MirroringRuleId::from("other"), "dentist@example.com", None);
        assert_ne!(whole.rule, other.rule);
        for (mark, generation) in [(&whole, 0), (&one, 31), (&one, 1_000)] {
            let uid = uid(&rule, mark, generation);
            assert_eq!(mark_in(&uid).as_ref(), Some(mark));
            assert_eq!(mark_in(&format!("{uid}@google.com")).as_ref(), Some(mark));
            assert!(uid.starts_with(&uid_prefix(&rule_tag(&rule))));
            assert!(!uid.contains("dentist") && !uid.contains("3f0c7f3e"));
            // Valid Google Calendar event ID constraints.
            assert!((5..=1024).contains(&uid.len()));
            assert!(uid.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'v')));
        }
        assert_ne!(uid(&rule, &whole, 0), uid(&rule, &whole, 1));
    }

    #[test]
    fn only_a_device_with_the_rule_can_seal_a_uid() {
        let rule = MirroringRuleId::from("3f0c7f3e-5a57-4a53-8f1c-0f4d6f0f7c11");
        let other = MirroringRuleId::from("other");
        let real = mark(&rule, "dentist@example.com", None);
        let time = crate::model::EventTime::AllDay {
            start: "2027-01-13".parse().unwrap(),
            end: "2027-01-14".parse().unwrap(),
        };
        let is_copy = |uid: String| {
            let mut event = Event::new("c".into(), "x", time.clone());
            event.uid = uid;
            is_copy_of(&rule, &event)
        };
        let genuine = uid(&rule, &real, 0);
        assert!(is_copy(genuine.clone()));
        assert!(is_copy(uid(&rule, &real, 40)));
        // Reading a marker from an existing copy cannot forge a valid seal for another event.
        assert!(!is_copy(uid(&other, &real, 0)));
        assert!(!is_copy(format!("{genuine}0")));
        let mut another = real.clone();
        another.source = mark(&rule, "lunch@example.com", None).source;
        assert!(!is_copy(genuine.replace(&real.source, &another.source)));
    }

    #[test]
    fn an_ordinary_uid_is_not_taken_for_a_copy() {
        for uid in ["", "mirrored", "mirrored-events@example.com", "4kq1v0"] {
            assert_eq!(mark_in(uid), None, "{uid}");
        }
    }
}
