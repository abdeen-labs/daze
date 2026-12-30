//! Padded alert payloads to minimize plaintext-length leakage.
//!
//! # Sizes
//!
//! Padded plaintexts are always one of [`ALERT_BUCKETS`]: 512, 1024, or 2048 bytes. Sealing
//! adds 45 bytes and Base64 expands 3 bytes to 4 characters, so the largest alert encodes to
//! `ceil((2048 + 45) / 3) * 4 = 2792` characters. APNs permits 4096 bytes for the full JSON
//! payload, leaving 1304 bytes for the envelope (`aps`, IDs, version), which needs ~400 bytes.
//! A 3072-byte bucket would Base64-encode to 4156 characters and exceed the APNs limit.
//!
//! 512 bytes fits a typical alert (60-byte title, 80-byte location, ~200-byte event
//! reference), placing nearly all alerts in the same bucket. Smaller buckets save little space
//! while leaking short vs. long titles.
//!
//! A call link never moves an alert into a larger bucket: it is included only if it fits in
//! what would otherwise be padding. The size of an alert therefore says nothing about whether
//! its event has a call, and a server can't tell meetings from other events by it. The cost is
//! that an alert that nearly fills its bucket loses its link. In a typical alert, about 140
//! bytes are free for one, and up to 350 with a short title and no location. Links to Zoom and
//! Google Meet take 30 to 90 bytes, and the longest common ones, to Teams, about 250.
//!
//! # Plaintext layout
//!
//! A big-endian `u16` content length, the content bytes, and zero padding up to the bucket
//! size. Content begins with version byte `1` followed by TLV fields (1-byte tag, `u16`
//! length, value bytes). Unknown tags are skipped so newer versions remain backward-compatible
//! with older notification service extensions.
//!
//! | Tag | Value |
//! | --- | --- |
//! | 1 | title, UTF-8 |
//! | 2 | location, UTF-8; omitted when empty |
//! | 3 | timed event: start and end, `i64` Unix seconds each |
//! | 4 | all-day event: first day and exclusive end day, `i32` days since 1970-01-01 each |
//! | 5 | calendar stable key, UTF-8 |
//! | 6 | event `uid`, UTF-8 |
//! | 7 | occurrence key, UTF-8 |
//! | 8 | timing: `1` + minutes `u32`; `2` + days before `u32` + minute of day `u16`; or `3` + snoozed-until `i64` |
//! | 9 | link to the event's call, UTF-8; never shortened, omitted when it doesn't fit |
//!
//! Exactly one of tags 3 and 4 is present. Tags 5 through 8 appear together or not at all.

use rand_core::CryptoRng;
use zeroize::Zeroizing;

use crate::encoding::{Reader, utf8};
use crate::seal::SEAL_OVERHEAD;
use crate::{AlertId, AlertKey, CalendarId, Error, Result};

const VERSION: u8 = 1;
const LENGTH_PREFIX: usize = 2;
const FIELD_HEADER: usize = 3;

/// The sizes a padded alert can have, before sealing.
pub const ALERT_BUCKETS: [usize; 3] = [512, 1024, 2048];
const LARGEST_BUCKET: usize = ALERT_BUCKETS[ALERT_BUCKETS.len() - 1];

/// The size of a sealed alert in the largest bucket.
pub const MAX_SEALED_ALERT_LEN: usize = LARGEST_BUCKET + SEAL_OVERHEAD;

/// Minimum byte budget reserved for location when title and location do not both fit.
const LOCATION_RESERVE: usize = 256;
const MAX_CALENDAR_KEY_LEN: usize = 256;
const MAX_UID_LEN: usize = 1024;
const MAX_OCCURRENCE_LEN: usize = 32;
/// Longer than any known join link, so a longer one is something else.
const MAX_CALL_LEN: usize = 512;
const ELLIPSIS: &str = "…";

/// Payload rendered by the notification service extension. The extension formats the body text
/// locally ("in 10 minutes, 3:00 PM") using the device's locale, time zone, and arrival time.
#[derive(Clone, PartialEq, Eq)]
pub struct AlertPayload {
    pub title: String,
    pub location: Option<String>,
    pub time: EventTime,
    /// Event identity used to open, snooze, and recompute the alert's ID during key rotation.
    /// Omitted on encode if any component exceeds its length cap; the alert still displays, and
    /// a rotation drops it until its calendar next publishes.
    pub event: Option<EventRef>,
    /// Link to the event's call, as it came from the event, so validate it before opening it.
    /// Omitted on encode if it is too long or would need a larger bucket.
    pub call: Option<String>,
}

/// Redacts all event details to prevent accidental logging.
impl std::fmt::Debug for AlertPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlertPayload").finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EventTime {
    /// Unix seconds.
    Timed { start: i64, end: i64 },
    /// Days since 1970-01-01, with `end_day` the day after the last. Kept as dates because an
    /// all-day event has no instant until a time zone is chosen.
    AllDay { first_day: i32, end_day: i32 },
}

#[derive(Clone, PartialEq, Eq)]
pub struct EventRef {
    /// What [`crate::IdKey::calendar_id`] is given for the event's calendar.
    pub calendar_key: String,
    pub uid: String,
    /// The text form of `daze_core`'s `OccurrenceKey`.
    pub occurrence: String,
    pub timing: AlertTiming,
}

/// Mirrors `daze_core`'s `AlertSpec`, plus snoozing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AlertTiming {
    Before {
        minutes: u32,
    },
    OnDay {
        days_before: u32,
        minute_of_day: u16,
    },
    /// Unix seconds.
    Snoozed {
        until: i64,
    },
}

impl AlertKey {
    /// Pads and seals an alert. `version` is the alert set revision created by the upload.
    /// Text exceeding the largest bucket is truncated at a UTF-8 character boundary with an
    /// ellipsis appended.
    pub fn seal(
        &self,
        calendar: CalendarId,
        alert: AlertId,
        version: u64,
        payload: &AlertPayload,
        rng: &mut impl CryptoRng,
    ) -> Vec<u8> {
        self.seal_padded(calendar, alert, version, &pad(&payload.encode()), rng)
    }

    /// Decrypts and decodes a sealed alert. On error, fall back to "Upcoming event".
    pub fn open(
        &self,
        calendar: CalendarId,
        alert: AlertId,
        version: u64,
        blob: &[u8],
    ) -> Result<AlertPayload> {
        let padded = self.open_padded(calendar, alert, version, blob)?;
        AlertPayload::decode(unpad(&padded)?)
    }
}

fn bucket_for(content_len: usize) -> usize {
    ALERT_BUCKETS
        .into_iter()
        .find(|bucket| *bucket >= LENGTH_PREFIX + content_len)
        .expect("encode never exceeds the largest bucket")
}

/// `content` always fits, because [`AlertPayload::encode`] cuts it to size.
fn pad(content: &[u8]) -> Zeroizing<Vec<u8>> {
    let bucket = bucket_for(content.len());
    let mut padded = Zeroizing::new(Vec::with_capacity(bucket));
    padded.extend((content.len() as u16).to_be_bytes());
    padded.extend(content);
    padded.resize(bucket, 0);
    padded
}

fn unpad(padded: &[u8]) -> Result<&[u8]> {
    if !ALERT_BUCKETS.contains(&padded.len()) {
        return Err(Error::Malformed);
    }
    let mut reader = Reader::new(padded);
    let len = reader.u16()?;
    let content = reader.take(usize::from(len))?;
    if reader.rest().iter().any(|byte| *byte != 0) {
        return Err(Error::Malformed);
    }
    Ok(content)
}

fn put_field(out: &mut Vec<u8>, tag: u8, value: &[u8]) {
    out.push(tag);
    out.extend((value.len() as u16).to_be_bytes());
    out.extend(value);
}

/// At most `limit` bytes of `text`, ending in an ellipsis if anything was cut.
fn shorten(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let cut = text.floor_char_boundary(limit.saturating_sub(ELLIPSIS.len()));
    format!("{}{ELLIPSIS}", text[..cut].trim_end())
}

impl EventRef {
    fn fits(&self) -> bool {
        self.calendar_key.len() <= MAX_CALENDAR_KEY_LEN
            && self.uid.len() <= MAX_UID_LEN
            && self.occurrence.len() <= MAX_OCCURRENCE_LEN
    }

    fn put(&self, out: &mut Vec<u8>) {
        put_field(out, 5, self.calendar_key.as_bytes());
        put_field(out, 6, self.uid.as_bytes());
        put_field(out, 7, self.occurrence.as_bytes());
        put_field(out, 8, &self.timing.encode());
    }
}

impl AlertTiming {
    fn encode(self) -> Vec<u8> {
        match self {
            Self::Before { minutes } => [&[1][..], &minutes.to_be_bytes()].concat(),
            Self::OnDay {
                days_before,
                minute_of_day,
            } => [
                &[2][..],
                &days_before.to_be_bytes(),
                &minute_of_day.to_be_bytes(),
            ]
            .concat(),
            Self::Snoozed { until } => [&[3][..], &until.to_be_bytes()].concat(),
        }
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(bytes);
        let timing = match reader.u8()? {
            1 => Self::Before {
                minutes: reader.u32()?,
            },
            2 => Self::OnDay {
                days_before: reader.u32()?,
                minute_of_day: reader.u16()?,
            },
            3 => Self::Snoozed {
                until: reader.i64()?,
            },
            _ => return Err(Error::Malformed),
        };
        reader.finish()?;
        Ok(timing)
    }
}

impl AlertPayload {
    fn encode(&self) -> Zeroizing<Vec<u8>> {
        let mut fixed = Zeroizing::new(Vec::with_capacity(LARGEST_BUCKET));
        match self.time {
            EventTime::Timed { start, end } => {
                let value = [start.to_be_bytes(), end.to_be_bytes()].concat();
                put_field(&mut fixed, 3, &value);
            }
            EventTime::AllDay { first_day, end_day } => {
                let value = [first_day.to_be_bytes(), end_day.to_be_bytes()].concat();
                put_field(&mut fixed, 4, &value);
            }
        }
        if let Some(event) = self.event.as_ref().filter(|event| event.fits()) {
            event.put(&mut fixed);
        }

        let location = self.location.as_deref().unwrap_or_default();
        let headers = if location.is_empty() { 1 } else { 2 } * FIELD_HEADER;
        // The limits on an event reference leave at least 690 bytes here.
        let room = LARGEST_BUCKET - LENGTH_PREFIX - 1 - fixed.len() - headers;
        let location_room = room.saturating_sub(self.title.len()).max(LOCATION_RESERVE);
        let location = Zeroizing::new(shorten(location, location_room));
        let title = Zeroizing::new(shorten(&self.title, room - location.len()));

        let mut out = Zeroizing::new(Vec::with_capacity(LARGEST_BUCKET));
        out.push(VERSION);
        put_field(&mut out, 1, title.as_bytes());
        if !location.is_empty() {
            put_field(&mut out, 2, location.as_bytes());
        }
        out.extend(fixed.iter());
        if let Some(call) = self.call.as_deref() {
            let free = bucket_for(out.len()) - LENGTH_PREFIX - out.len();
            if call.len() <= MAX_CALL_LEN && FIELD_HEADER + call.len() <= free {
                put_field(&mut out, 9, call.as_bytes());
            }
        }
        out
    }

    fn decode(content: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(content);
        reader.version(VERSION)?;
        let mut fields: [Option<&[u8]>; 10] = [None; 10];
        while !reader.is_empty() {
            let tag = usize::from(reader.u8()?);
            let len = reader.u16()?;
            let value = reader.take(usize::from(len))?;
            if let Some(slot) = fields.get_mut(tag)
                && slot.replace(value).is_some()
            {
                return Err(Error::Malformed);
            }
        }
        let text = |tag: usize| fields[tag].map(utf8).transpose();

        let time = match (fields[3], fields[4]) {
            (Some(value), None) => {
                let mut reader = Reader::new(value);
                let time = EventTime::Timed {
                    start: reader.i64()?,
                    end: reader.i64()?,
                };
                reader.finish()?;
                time
            }
            (None, Some(value)) => {
                let mut reader = Reader::new(value);
                let time = EventTime::AllDay {
                    first_day: reader.u32()? as i32,
                    end_day: reader.u32()? as i32,
                };
                reader.finish()?;
                time
            }
            _ => return Err(Error::Malformed),
        };
        let event = match (text(5)?, text(6)?, text(7)?, fields[8]) {
            (Some(calendar_key), Some(uid), Some(occurrence), Some(timing)) => Some(EventRef {
                calendar_key,
                uid,
                occurrence,
                timing: AlertTiming::decode(timing)?,
            }),
            (None, None, None, None) => None,
            _ => return Err(Error::Malformed),
        };
        Ok(Self {
            title: text(1)?.ok_or(Error::Malformed)?,
            location: text(2)?,
            time,
            event,
            call: text(9)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(title: String, location: Option<String>) -> AlertPayload {
        AlertPayload {
            title,
            location,
            time: EventTime::Timed { start: 1, end: 2 },
            event: None,
            call: None,
        }
    }

    /// Version, title header and the time field.
    const FIXED: usize = 1 + 3 + 19;

    #[test]
    fn padding_moves_up_exactly_at_each_bucket_boundary() {
        for (index, bucket) in ALERT_BUCKETS.into_iter().enumerate() {
            let fits = payload("a".repeat(bucket - 2 - FIXED), None);
            assert_eq!(pad(&fits.encode()).len(), bucket);
            assert_eq!(
                AlertPayload::decode(unpad(&pad(&fits.encode())).unwrap()),
                Ok(fits)
            );
            if let Some(next) = ALERT_BUCKETS.get(index + 1) {
                let over = payload("a".repeat(bucket - 2 - FIXED + 1), None);
                assert_eq!(pad(&over.encode()).len(), *next);
            }
        }
    }

    #[test]
    fn text_one_byte_too_long_is_cut_and_ends_in_an_ellipsis() {
        let limit = LARGEST_BUCKET - 2 - FIXED;
        let long = payload("a".repeat(limit + 1), None);
        let shown = AlertPayload::decode(&long.encode()).unwrap();
        assert_eq!(shown.title, format!("{}…", "a".repeat(limit - 3)));
    }

    #[test]
    fn a_cut_never_splits_a_character() {
        for character in ["é", "漢", "🗓"] {
            for offset in 0..4 {
                let long = payload("a".repeat(offset) + &character.repeat(2000), None);
                let encoded = long.encode();
                assert_eq!(pad(&encoded).len(), LARGEST_BUCKET);
                let shown = AlertPayload::decode(&encoded).unwrap().title;
                let kept = shown.strip_suffix('…').unwrap();
                assert!(long.title.starts_with(kept));
                assert!(shown.len() > LARGEST_BUCKET - 40);
            }
        }
    }

    #[test]
    fn a_long_title_leaves_room_for_the_location() {
        let long = payload("t".repeat(5000), Some("l".repeat(5000)));
        let shown = AlertPayload::decode(&long.encode()).unwrap();
        assert_eq!(shown.location.unwrap().len(), LOCATION_RESERVE);
        assert!(shown.title.len() > 1500);
        let short_title = payload("t".into(), Some("l".repeat(5000)));
        let shown = AlertPayload::decode(&short_title.encode()).unwrap();
        assert_eq!(shown.title, "t");
        assert!(shown.location.unwrap().len() > 1900);
    }

    #[test]
    fn the_largest_event_reference_fits_and_a_larger_one_is_left_out() {
        let mut alert = payload("t".repeat(5000), Some("l".repeat(5000)));
        let mut event = EventRef {
            calendar_key: "c".repeat(MAX_CALENDAR_KEY_LEN),
            uid: "u".repeat(MAX_UID_LEN),
            occurrence: "o".repeat(MAX_OCCURRENCE_LEN),
            timing: AlertTiming::Snoozed { until: i64::MAX },
        };
        alert.event = Some(event.clone());
        let shown = AlertPayload::decode(unpad(&pad(&alert.encode())).unwrap()).unwrap();
        assert!(shown.event == Some(event.clone()));
        assert!(shown.title.len() > 400);
        event.uid.push('u');
        alert.event = Some(event);
        assert!(
            AlertPayload::decode(&alert.encode())
                .unwrap()
                .event
                .is_none()
        );
    }

    #[test]
    fn a_call_link_only_uses_what_would_be_padding() {
        let link = "https://meet.google.com/abc-defg-hij";
        let field = FIELD_HEADER + link.len();
        for bucket in ALERT_BUCKETS {
            let full = bucket - LENGTH_PREFIX - FIXED;
            for (title, is_kept) in [
                (full - field, true),
                (full - field + 1, false),
                (full, false),
            ] {
                let without = payload("a".repeat(title), None);
                let with = AlertPayload {
                    call: Some(link.into()),
                    ..without.clone()
                };
                let padded = pad(&with.encode());
                assert_eq!(padded.len(), pad(&without.encode()).len());
                let shown = AlertPayload::decode(unpad(&padded).unwrap()).unwrap();
                assert_eq!(shown.title, without.title);
                assert_eq!(shown.call.as_deref(), is_kept.then_some(link));
            }
        }
    }

    #[test]
    fn a_call_link_that_is_too_long_is_left_out_whole() {
        let mut alert = payload("a".repeat(600), Some("Room 4".into()));
        for (len, is_kept) in [(MAX_CALL_LEN, false), (300, true)] {
            alert.call = Some("c".repeat(len));
            let shown = AlertPayload::decode(&alert.encode()).unwrap();
            assert_eq!(shown.call.is_some(), is_kept);
        }
        alert.title = "a".repeat(1100);
        for (len, is_kept) in [(MAX_CALL_LEN, true), (MAX_CALL_LEN + 1, false)] {
            alert.call = Some("c".repeat(len));
            let shown = AlertPayload::decode(&alert.encode()).unwrap();
            assert_eq!(shown.call, alert.call.clone().filter(|_| is_kept));
        }
    }

    #[test]
    fn unknown_fields_are_skipped() {
        let known = payload("Standup".into(), None);
        let mut content = known.encode().to_vec();
        put_field(&mut content, 200, b"from a later version");
        assert_eq!(AlertPayload::decode(&content), Ok(known));
    }

    #[test]
    fn malformed_content_is_refused() {
        let good = payload("Standup".into(), None).encode().to_vec();
        let mut twice = good.clone();
        put_field(&mut twice, 1, b"again");
        assert_eq!(AlertPayload::decode(&twice), Err(Error::Malformed));
        assert_eq!(
            AlertPayload::decode(&good[..good.len() - 1]),
            Err(Error::Malformed)
        );
        assert_eq!(
            AlertPayload::decode(&[2]),
            Err(Error::UnsupportedVersion(2))
        );
        let mut padded = pad(&good).to_vec();
        *padded.last_mut().unwrap() = 1;
        assert_eq!(unpad(&padded), Err(Error::Malformed));
    }
}
