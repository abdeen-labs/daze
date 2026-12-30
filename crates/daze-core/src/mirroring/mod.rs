//! Mirroring rules: copying the events of one calendar into another and keeping the copies up to
//! date, so that time taken in the one shows in the other.
//!
//! Not to be confused with `mirror.rs` in `daze-app`, which turns database rows into encrypted
//! sync records and back. This module only makes events. The rules themselves sync that way.
//!
//! - [`copies`] works out what a rule makes of a source event.
//! - [`plan`] compares that with the copies that are there and decides what to write.
//! - The engine (`engine/mirroring.rs`) reads both calendars, applies the plan and says why a
//!   rule waits. The Google provider (`google/mirrored.rs`) sends the writes.
//!
//! # What marks a copy
//!
//! Every copy carries a [`Mirror`]: a hash of the rule's random ID, and a hash of what the source
//! event is called, keyed with that ID. The two together also make the copy's `uid`, which starts
//! with [`PREFIX`]. Two devices that make the same copy therefore give it the same ID.
//!
//! The rule's ID is the secret behind this. It is in the database and in encrypted sync records,
//! never in a calendar or a log. So nobody else can test a guess about the source, or make a `uid`
//! that passes for one of a copy: each ends in a seal made with the ID.
//!
//! # A mark is a claim
//!
//! Whoever sends an invitation or publishes a feed chooses its `uid`, and whoever can write to a
//! calendar can put anything on its events. Copies are hidden, never alert and can't be edited, so
//! an event only counts as one if a rule on this device sealed its `uid` ([`is_copy_of`]) and it is
//! in the calendar that the rule copies to. Any other event with a mark is an ordinary event. That
//! includes a copy on a device that doesn't have its rule yet, or no longer. It still has an empty
//! list of alerts of its own.
//!
//! The one thing a mark does without proof is to keep an event from being copied, so that two rules
//! can point at each other even when each is known to a different device only. A sender can use
//! that to keep an invitation from showing as busy elsewhere, and nothing else.
//!
//! # Series
//!
//! A series becomes one series. An occurrence that was deleted, moved or changed is left out of
//! that copy with an exclusion date, and what became of it is a copy of its own. The other way,
//! changed occurrences inside the copy, needs several requests to Google for one series. Those
//! can fail halfway, and Google drops them whenever the series moves.
//!
//! # Which calendars
//!
//! Any calendar can be a source. An iCloud calendar can't be a destination:
//!
//! - EventKit has no field for a mark. The one that comes close, the link, is shown to the user
//!   and open to change, and nothing says that iCloud returns it unchanged.
//! - EventKit doesn't say when it last synced, so a copy that another device made and that hasn't
//!   arrived can't be told from one that isn't there. Two devices would both make it.
//! - Other devices know an iCloud calendar only by its name and color. A calendar that someone
//!   shared under the same name would receive the copies.
//!
//! # Several devices
//!
//! Every device runs the rules, and one can be behind with either calendar. A device acts at once
//! when what it wants has changed since it last looked. If it is the destination that changed, or
//! holds a copy this device knows nothing about, another device may know better: it waits
//! ([`plan::Settings::patience`]), and longer each time.

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

use crate::model::{
    Calendar, CalendarId, Event, Mirror, MirroringRuleId, OccurrenceKey, SourceKind,
};

pub mod copies;
pub mod plan;

/// What the `uid` of every copy starts with.
pub const PREFIX: &str = "mirrored";
const RULE_LENGTH: usize = 16;
const SOURCE_LENGTH: usize = 26;
const SEAL_LENGTH: usize = 26;

/// "Characters used in base32hex encoding", which is what Google allows in an event's ID.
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

/// The part of the mark that all copies of a rule share.
pub fn rule_tag(rule: &MirroringRuleId) -> String {
    let mut hash = Sha256::new_with_prefix(b"daze mirroring rule v1\0");
    hash.update(rule.as_str());
    base32hex(&hash.finalize(), RULE_LENGTH)
}

/// A hash that only a device with the rule can make. `purpose` keeps the kinds apart.
fn keyed(rule: &MirroringRuleId, purpose: &str, text: &str, length: usize) -> String {
    // An HMAC takes a key of any length.
    let mut hash = Hmac::<Sha256>::new_from_slice(rule.as_str().as_bytes())
        .unwrap_or_else(|_| unreachable!("HMAC takes any key"));
    hash.update(format!("daze mirroring {purpose} v1\0{text}").as_bytes());
    base32hex(&hash.finalize().into_bytes(), length)
}

/// The mark of the copy of an event, or of one occurrence that differs from its series.
pub fn mark(rule: &MirroringRuleId, uid: &str, occurrence: Option<&OccurrenceKey>) -> Mirror {
    let occurrence = occurrence.map(OccurrenceKey::to_string).unwrap_or_default();
    // An occurrence key never holds a colon, so no two pairs run together.
    let source = format!("{occurrence}:{uid}");
    Mirror {
        rule: rule_tag(rule),
        source: keyed(rule, "source", &source, SOURCE_LENGTH),
    }
}

fn seal(rule: &MirroringRuleId, mark: &Mirror, generation: &str) -> String {
    let text = format!("{}{}{generation}", mark.rule, mark.source);
    keyed(rule, "seal", &text, SEAL_LENGTH)
}

/// What the `uid`s of a rule's copies start with.
pub fn uid_prefix(rule_tag: &str) -> String {
    format!("{PREFIX}{rule_tag}")
}

/// The `uid` of a copy. Google doesn't take an ID again after the event that had it was deleted,
/// so each has as many as it needs, counted by `generation`.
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

/// The mark, seal and generation in a `uid` that looks like one of a copy.
fn parts(uid: &str) -> Option<(Mirror, &str, &str)> {
    // Google's feeds add "@google.com".
    let name = uid.split('@').next()?;
    let tags = name.strip_prefix(PREFIX)?;
    let is_valid = tags
        .bytes()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'v'));
    let (rule, rest) = tags.split_at_checked(RULE_LENGTH).filter(|_| is_valid)?;
    let (source, rest) = rest.split_at_checked(SOURCE_LENGTH)?;
    // The seal comes last, so that sorting by ID puts the first generation first.
    let (generation, seal) = rest.split_at_checked(rest.len().checked_sub(SEAL_LENGTH)?)?;
    let mark = Mirror {
        rule: rule.to_string(),
        source: source.to_string(),
    };
    (!generation.is_empty()).then_some((mark, seal, generation))
}

/// The mark that a `uid` claims to have been made from. Only [`is_copy_of`] says whether it was.
pub fn mark_in(uid: &str) -> Option<Mirror> {
    parts(uid).map(|(mark, _, _)| mark)
}

/// Whether the rule made this event, or the series it belongs to. The caller checks that it is in
/// the rule's calendar.
///
/// An invitation never is, even under the `uid` of a copy that its sender could see.
pub fn is_copy_of(rule: &MirroringRuleId, event: &Event) -> bool {
    let is_invitation = event
        .attendees
        .iter()
        .any(|one| one.is_self && !one.is_organizer);
    !is_invitation
        && parts(&event.uid).is_some_and(|(mark, sealed, generation)| {
            mark.rule == rule_tag(rule) && sealed == seal(rule, &mark, generation)
        })
}

/// Whether the calendar that a rule has as its source on this device can be relied on to be that
/// source. Other devices know an iCloud calendar only by what it is called, which anyone who
/// shares one picks, so the user has to have chosen or confirmed it here.
pub fn is_certain_source(source: &Calendar, confirmed: Option<&CalendarId>) -> bool {
    source.source != SourceKind::ICloud || confirmed == Some(&source.id)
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
        assert_ne!(
            whole,
            mark(&MirroringRuleId::from("other"), "dentist@example.com", None)
        );
        for (mark, generation) in [(&whole, 0), (&one, 31), (&one, 1_000)] {
            let uid = uid(&rule, mark, generation);
            assert_eq!(mark_in(&uid).as_ref(), Some(mark));
            assert_eq!(mark_in(&format!("{uid}@google.com")).as_ref(), Some(mark));
            assert!(uid.starts_with(&uid_prefix(&rule_tag(&rule))));
            assert!(!uid.contains("dentist") && !uid.contains("3f0c7f3e"));
            // What Google takes as an ID.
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
        // The mark can be read off any copy. It is no use for another event.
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
