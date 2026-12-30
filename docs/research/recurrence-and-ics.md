# Recurrence, time zones and ICS (researched 2026-12-29)

## Decisions
- `jiff = "1"` with features `serde` and `tzdb-bundle-always`. Apple platforms read the
  system zoneinfo and the bundle is only a fallback; iOS sandbox access is not documented by
  jiff, which is why the bundle is on.
- `rrule = "0.14"` for RRULE expansion, bridged as described below. No reputable jiff-native
  RRULE crate exists yet (`occur` and others are weeks old).
- `icalendar = "0.17"` for ICS, parser layer only. 0.18 is jiff-native but still a release
  candidate; using only the parser layer makes the later move trivial. `ical` and `calcard`
  are archived.
- DST policy everywhere: `jiff::tz::Disambiguation::Compatible`. A local time in a gap shifts
  forward (02:30 becomes 03:30), and a repeated local time means the first one. This matches
  RFC 5545 §3.3.5 and verified erratum 4271 (shift, don't drop).

## rrule 0.14 facts
- Built on `chrono` 0.4 and `chrono-tz` 0.10. Features: `serde`, `by-easter`, `exrule`.
- `set.after(lo).before(hi).all(limit: u16)` enforces limits (including 100,000 loop
  iterations) and reports `result.limited`. `all_unchecked()` and the raw iterator do not.
  SECURITY.md warns hostile rules can still cost seconds of CPU or panic: treat feeds as
  untrusted, cap rule length, and catch failures per event.
- Parsed `DTSTART`, `EXDATE` or `RDATE` in a DST gap or overlap make parsing **fail**. An
  instance whose local midnight is missing or ambiguous is silently dropped. `UNTIL` without
  `Z`, and date-only values, parse in the *system local zone*.
- Open deviations: #109/#115 (DST duplicates or skips, mainly sub-daily), #119 (a `DTSTART`
  that doesn't match the rule is not emitted; Google emits it), #146 (`VALUE=DATE` on
  `EXDATE`), #150 (`RDATE` equal to a rule instance is emitted twice), #152 (sub-daily rules
  lose occurrences), #153 (mixed `BYDAY` such as `TH,-2SA` is intersected, not unioned).

## The bridge: expand in "fake UTC" civil time
Feed rrule only floating civil time labeled as UTC, and handle zones, RDATE, EXDATE and
overrides ourselves. This sidesteps the parse failures, the midnight drop, the local-zone
parsing and any skew between chrono-tz's bundled tzdb and the system one jiff reads.

```rust
// DTSTART:{local civil}Z   (all-day: {date}T000000Z)
// UNTIL: instant -> civil in the event's zone, relabel Z, pad, then filter exactly afterwards
let text = format!("DTSTART:{}Z\nRRULE:{rule}", start.strftime("%Y%m%dT%H%M%S"));
let set: rrule::RRuleSet = text.parse()?;
// window: convert to civil, pad by 2 days plus the event's duration
for d in set.after(lo).before(hi).all(10_000).dates {
    let civil = jiff::civil::date(d.year() as i16, d.month() as i8, d.day() as i8)
        .at(d.hour() as i8, d.minute() as i8, d.second() as i8, 0);
    let zoned = zone.to_ambiguous_zoned(civil).compatible()?;
    // keep if zoned.timestamp() <= until
}
// then: add DTSTART and RDATEs, remove EXDATEs and overridden instances, sort, dedup, clip
```
Sub-daily rules (`FREQ=HOURLY` and finer) need separate care under this scheme: Google's UI
doesn't offer them but ICS feeds can contain them.

## ICS parsing with `icalendar`
- Handles line folding and TEXT escapes. `VTIMEZONE` is parsed as a generic component and
  **not interpreted**. `EXDATE`/`RDATE` need comma-splitting and `TZID` reading by hand. A
  second `RRULE` line may be lost by the typed layer, so read properties from the parser layer.
- Real feeds are messy. Build fixtures shaped like Outlook, iCloud and Google exports.

## Resolving `TZID`, in order
1. `jiff::tz::TimeZone::get(tzid)`.
2. Strip vendor path prefixes (`/mozilla.org/.../Area/City`, `/freeassociation.sourceforge.net/...`) and retry.
3. Map Windows names ("Pacific Standard Time") to IANA. Candidates: `localzone` 0.3
   (`win_zone_to_iana`, Apache-2.0, last release 2024) or `windows-timezones` 0.5 (2025). A
   small table generated from CLDR `windowsZones.xml` checked into the repo is also fine.
4. Hints inside the `VTIMEZONE`: `X-LIC-LOCATION`, `X-MICROSOFT-CDO-TZID`.
5. Truly custom zones: evaluate the `VTIMEZONE` `STANDARD`/`DAYLIGHT` rules (a POSIX TZ string
   built from the current rules is a possible shortcut).
6. Last resort: the feed's `X-WR-TIMEZONE`, and flag the event.

## Semantics to match Google
- A recurring event is expanded in its `start.timeZone`: the wall time stays fixed across DST.
- Google's `recurrence` holds `RRULE`, `EXRULE`, `RDATE` and `EXDATE` lines only, never
  `DTSTART`/`DTEND`. For all-day events the zone has no significance and EXDATE/RDATE are dates.
- A moved instance carries `recurringEventId` and `originalStartTime` (where the rule placed
  it; stable even after the move). A cancelled instance is an exception with
  `status=cancelled` carrying little else.
- "This and following": trim the original series with `UNTIL` just before the target
  instance, then insert a new series starting at the target. Later exceptions are not carried
  over by Google.
- RFC 5545: `UNTIL` is inclusive and matches `DTSTART`'s value type (DATE for all-day, UTC for
  zoned, floating for floating). A `DTSTART` that doesn't match the rule is undefined by the
  RFC; Google emits it.
- Not verifiable without a Google account: Google's gap/overlap handling, how an unmatched
  `DTSTART` counts toward `COUNT`, and a date-only `UNTIL` on a timed series. Fixtures to keep:
  02:30 and 01:30 weekly series in `America/New_York`, and a zone whose transition is at midnight.

Sources: crates.io and docs.rs for jiff, rrule, icalendar; github.com/rrule-rs/rrule (source,
issues, SECURITY.md); developers.google.com/workspace/calendar/api/guides/recurringevents and
the events reference; RFC 5545 and errata 4271.
