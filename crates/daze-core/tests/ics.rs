//! Reading feeds shaped like the ones real exporters produce, and feeds that are broken.

use std::time::{Duration, Instant};

use daze_core::ics::{self, ParsedFeed, decode_text, parse_feed};
use daze_core::model::{
    Availability, CalendarId, Event, EventAlerts, EventStatus, EventTime, OccurrenceKey,
    RsvpStatus, Visibility, Zone,
};
use jiff::civil::{DateTime, date};
use jiff::tz::TimeZone;

/// Fixtures are stored with bare line feeds; exporters send CRLF.
fn fixture(name: &str) -> String {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).unwrap().replace('\n', "\r\n")
}

fn parse(text: &str) -> ParsedFeed {
    parse_feed(text, &CalendarId::from("calendar")).unwrap()
}

/// A calendar holding `body`, which is one or more components.
fn calendar(body: &str) -> String {
    format!("BEGIN:VCALENDAR\nVERSION:2.0\n{body}\nEND:VCALENDAR\n")
}

/// A calendar holding one event with these lines.
fn one_event(lines: &str) -> String {
    calendar(&format!("BEGIN:VEVENT\nUID:one\n{lines}\nEND:VEVENT"))
}

fn titled<'a>(feed: &'a ParsedFeed, title: &str) -> &'a Event {
    feed.events
        .iter()
        .find(|event| event.title == title)
        .unwrap_or_else(|| panic!("no event titled {title}"))
}

fn timed(start: DateTime, end: DateTime, zone: Zone) -> EventTime {
    EventTime::Timed {
        start,
        start_zone: zone.clone(),
        end,
        end_zone: zone,
    }
}

fn keys(texts: &[&str]) -> Vec<OccurrenceKey> {
    texts.iter().map(|text| text.parse().unwrap()).collect()
}

fn ids(feed: &ParsedFeed) -> Vec<String> {
    feed.events.iter().map(|e| e.id.to_string()).collect()
}

#[test]
fn a_google_event_keeps_its_details() {
    let feed = parse(&fixture("google.ics"));
    assert_eq!(feed.name.as_deref(), Some("Lantern Studio"));
    assert_eq!(feed.warnings, Vec::<String>::new());
    assert_eq!(feed.events.len(), 4);

    let event = titled(&feed, "Glaze review");
    assert_eq!(event.uid, "3k9v0lantern1@google.com");
    assert_eq!(
        event.time,
        timed(
            date(2027, 1, 12).at(19, 0, 0, 0),
            date(2027, 1, 12).at(20, 0, 0, 0),
            Zone::utc()
        )
    );
    assert_eq!(
        event.notes.as_deref(),
        Some("Bring samples, notes; and tea.\n\nBack slash: \\ done")
    );
    assert_eq!(event.location.as_deref(), Some("12 Harbor Lane, Loft 3"));
    assert_eq!(event.status, EventStatus::Tentative);
    assert_eq!(event.availability, Availability::Free);
    assert_eq!(event.visibility, Visibility::Private);
    assert_eq!(event.sequence, 2);
    assert_eq!(event.alerts, EventAlerts::Inherit);
    assert_eq!(
        event.created_at.unwrap().to_string(),
        "2026-12-01T08:30:00Z"
    );
    assert_eq!(
        event.updated_at.unwrap().to_string(),
        "2026-12-20T14:15:00Z"
    );

    let conference = event.conference.as_ref().unwrap();
    assert_eq!(conference.url, "https://meet.google.com/kqz-wert-ypo");
    assert_eq!(conference.label.as_deref(), Some("Google Meet"));
    assert_eq!(event.attachments[0].url, "https://drive.example/file/d/1");
    assert_eq!(event.attachments[0].title.as_deref(), Some("glazes.pdf"));

    let organizer = event.organizer.as_ref().unwrap();
    assert_eq!(organizer.name.as_deref(), Some("Mara Quill"));
    let [mara, theo, kiln] = event.attendees.as_slice() else {
        panic!("expected three attendees");
    };
    assert!(mara.is_organizer && mara.rsvp == RsvpStatus::Accepted);
    assert_eq!(theo.person.email.as_deref(), Some("theo@lantern.example"));
    assert_eq!(theo.person.name, None);
    assert!(theo.is_optional && theo.rsvp == RsvpStatus::Tentative);
    assert_eq!(theo.comment.as_deref(), Some("Running late"));
    assert!(kiln.is_resource && kiln.rsvp == RsvpStatus::Declined);
}

#[test]
fn a_google_series_has_its_moved_and_cancelled_occurrences_attached() {
    let feed = parse(&fixture("google.ics"));
    let series = titled(&feed, "Studio standup");
    assert_eq!(
        series.time,
        timed(
            date(2027, 1, 4).at(9, 0, 0, 0),
            date(2027, 1, 4).at(9, 30, 0, 0),
            Zone::named("America/New_York")
        )
    );
    assert_eq!(series.created_at, None);
    let recurrence = series.recurrence.as_ref().unwrap();
    assert_eq!(
        recurrence.rules,
        ["FREQ=WEEKLY;UNTIL=20270630T035959Z;BYDAY=MO"]
    );
    // One exclusion on each side of the change to daylight saving time.
    assert_eq!(
        recurrence.excluded_dates,
        keys(&["20270118T140000Z", "20270315T130000Z"])
    );

    let moved = titled(&feed, "Studio standup (moved)");
    let origin = moved.override_of.as_ref().unwrap();
    assert_eq!(origin.series_id, series.id);
    assert_eq!(origin.key.to_string(), "20270125T140000Z");
    assert_eq!(moved.uid, series.uid);

    let cancelled = feed.events.iter().find(|e| e.is_cancelled()).unwrap();
    let origin = cancelled.override_of.as_ref().unwrap();
    assert_eq!(origin.series_id, series.id);
    assert_eq!(origin.key.to_string(), "20270201T140000Z");
}

#[test]
fn an_icloud_feed_keeps_zones_floating_times_and_all_day_spans() {
    let feed = parse(&fixture("icloud.ics"));
    assert_eq!(feed.color.as_deref(), Some("#1BADF8"));
    assert_eq!(feed.warnings, Vec::<String>::new());
    // The to-do is not an event.
    assert_eq!(feed.events.len(), 3);

    let dinner = titled(&feed, "Dîner chez Odile");
    assert_eq!(dinner.time.start_zone(), &Zone::named("Europe/Paris"));
    assert_eq!(
        dinner.location.as_deref(),
        Some("Chez Odile\n4 Rue des Tilleuls, 69001 Lyon")
    );
    assert_eq!(dinner.url.as_deref(), Some("https://odile.example/menu"));

    let ferns = titled(&feed, "Water the ferns");
    assert_eq!(ferns.time.start_zone(), &Zone::Floating);
    assert_eq!(
        ferns.recurrence.as_ref().unwrap().excluded_dates,
        keys(&["20270107T070000"])
    );

    assert_eq!(
        titled(&feed, "Lake house").time,
        EventTime::AllDay {
            start: date(2027, 7, 10),
            end: date(2027, 7, 24)
        }
    );
}

#[test]
fn an_outlook_feed_maps_windows_and_customized_zones_to_iana() {
    let feed = parse(&fixture("outlook.ics"));
    let planning = titled(&feed, "Quarterly planning");
    assert_eq!(
        planning.time.start_zone(),
        &Zone::named("America/Los_Angeles")
    );
    assert_eq!(
        planning.recurrence.as_ref().unwrap().excluded_dates,
        keys(&["20270119T170000Z", "20270202T170000Z"])
    );
    let conference = planning.conference.as_ref().unwrap();
    assert_eq!(conference.label.as_deref(), Some("Microsoft Teams"));
    assert!(
        conference
            .url
            .contains("/l/meetup-join/19%3ameeting_ZmFrZQ")
    );

    // "Customized Time Zone" has central European rules and says so nowhere.
    let call = titled(&feed, "Supplier call");
    assert_eq!(call.time.start_zone(), &Zone::named("Europe/Berlin"));
    assert_eq!(call.availability, Availability::Free);
    assert_eq!(feed.warnings.len(), 1);
    assert!(feed.warnings[0].contains("Customized Time Zone"));

    assert_eq!(
        titled(&feed, "Company retreat").time,
        EventTime::AllDay {
            start: date(2027, 5, 10),
            end: date(2027, 5, 12)
        }
    );
}

#[test]
fn a_holiday_feed_has_yearly_all_day_series() {
    let feed = parse(&fixture("holidays.ics"));
    assert_eq!(feed.color.as_deref(), Some("#FF8C00"));
    let founders = titled(&feed, "Founders’ Day");
    assert_eq!(
        founders.time,
        EventTime::AllDay {
            start: date(2020, 3, 1),
            end: date(2020, 3, 2)
        }
    );
    assert_eq!(founders.recurrence.as_ref().unwrap().rules, ["FREQ=YEARLY"]);
    let harvest = titled(&feed, "Harvest Day").recurrence.as_ref().unwrap();
    assert_eq!(harvest.excluded_dates, keys(&["20211122"]));
    assert_eq!(
        titled(&feed, "Midwinter").time,
        EventTime::AllDay {
            start: date(2027, 12, 21),
            end: date(2027, 12, 23)
        }
    );
}

#[test]
fn reading_a_feed_twice_gives_the_same_ids() {
    for name in ["google.ics", "icloud.ics", "outlook.ics", "holidays.ics"] {
        let text = fixture(name);
        let first = parse(&text);
        assert_eq!(first, parse(&text), "{name}");
        let mut unique = ids(&first);
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), first.events.len(), "{name}");

        // Two subscriptions to one feed must not share rows.
        let other = parse_feed(&text, &CalendarId::from("other")).unwrap();
        assert!(ids(&other).iter().all(|id| !ids(&first).contains(id)));
    }
}

#[test]
fn line_endings_do_not_change_the_result() {
    let text = fixture("google.ics");
    assert_eq!(parse(&text), parse(&text.replace("\r\n", "\n")));
}

#[test]
fn a_character_split_by_a_fold_is_put_back_together() {
    let text = one_event("DTSTART:20270101T100000Z\nSUMMARY:Café").replace('\n', "\r\n");
    let split = text.find('é').unwrap() + 1;
    let mut bytes = text.into_bytes();
    bytes.splice(split..split, *b"\r\n ");
    assert!(std::str::from_utf8(&bytes).is_err());
    assert_eq!(parse(&decode_text(&bytes)).events[0].title, "Café");
}

#[test]
fn a_byte_order_mark_is_ignored() {
    let text = format!("\u{feff}{}", fixture("holidays.ics"));
    assert_eq!(parse(&text).events.len(), 3);
    assert_eq!(parse(&decode_text(text.as_bytes())).events.len(), 3);
}

#[test]
fn property_names_and_parameters_ignore_case() {
    let feed = parse(&one_event(
        "dtstart;tzid=America/New_York:20270101T100000\nsummary:Tea\\, then cake",
    ));
    assert_eq!(feed.events[0].title, "Tea, then cake");
    assert_eq!(
        feed.events[0].time.start_zone(),
        &Zone::named("America/New_York")
    );
}

#[test]
fn the_end_comes_from_the_duration_or_the_default() {
    let time = |lines: &str| parse(&one_event(lines)).events[0].time.clone();
    let utc = |h1, m1, h2, m2| {
        let day = date(2027, 1, 1);
        timed(day.at(h1, m1, 0, 0), day.at(h2, m2, 0, 0), Zone::utc())
    };
    assert_eq!(
        time("DTSTART:20270101T100000Z\nDURATION:PT1H30M"),
        utc(10, 0, 11, 30)
    );
    assert_eq!(time("DTSTART:20270101T100000Z"), utc(10, 0, 10, 0));
    assert_eq!(
        time("DTSTART;VALUE=DATE:20270101"),
        EventTime::AllDay {
            start: date(2027, 1, 1),
            end: date(2027, 1, 2)
        }
    );
}

#[test]
fn a_duration_is_exact_across_a_repeated_hour() {
    let feed = parse(&one_event(
        "DTSTART;TZID=America/New_York:20271107T003000\nDURATION:PT2H",
    ));
    let time = &feed.events[0].time;
    let length = time
        .end_instant(&TimeZone::UTC)
        .unwrap()
        .duration_since(time.start_instant(&TimeZone::UTC).unwrap());
    assert_eq!(length.as_secs(), 7_200);
}

#[test]
fn an_end_before_the_start_is_ignored() {
    let feed = parse(&one_event(
        "DTSTART:20270101T100000Z\nDTEND:20270101T090000Z\nSUMMARY:Backward",
    ));
    let ten = date(2027, 1, 1).at(10, 0, 0, 0);
    assert_eq!(feed.events[0].time, timed(ten, ten, Zone::utc()));
    assert_eq!(feed.warnings.len(), 1);
}

#[test]
fn every_rule_and_extra_date_is_kept() {
    let feed = parse(&one_event(
        "DTSTART;TZID=America/New_York:20270104T090000\n\
         RRULE:FREQ=WEEKLY;BYDAY=MO\n\
         RRULE:FREQ=MONTHLY;BYMONTHDAY=1\n\
         EXRULE:FREQ=YEARLY;BYMONTH=8\n\
         RDATE;VALUE=PERIOD:20270110T140000Z/PT1H,20270111T140000Z/20270111T150000Z\n\
         RDATE;TZID=America/New_York:20270705T090000\n\
         EXDATE;VALUE=DATE:20270118\n\
         EXDATE:20270125T090000",
    ));
    let recurrence = feed.events[0].recurrence.as_ref().unwrap();
    assert_eq!(
        recurrence.rules,
        ["FREQ=WEEKLY;BYDAY=MO", "FREQ=MONTHLY;BYMONTHDAY=1"]
    );
    assert_eq!(recurrence.exclusion_rules, ["FREQ=YEARLY;BYMONTH=8"]);
    assert_eq!(
        recurrence.extra_dates,
        keys(&["20270110T140000Z", "20270111T140000Z", "20270705T130000Z"])
    );
    // A bare date and a time without its zone both still name the 9:00 occurrence.
    assert_eq!(
        recurrence.excluded_dates,
        keys(&["20270118T140000Z", "20270125T140000Z"])
    );
}

#[test]
fn an_override_without_its_series_is_a_single_event() {
    let feed = parse(&one_event(
        "RECURRENCE-ID:20270104T090000Z\nDTSTART:20270105T090000Z\nSUMMARY:Orphan",
    ));
    assert_eq!(feed.events.len(), 1);
    assert_eq!(feed.events[0].override_of, None);
    assert_eq!(feed.events[0].recurrence, None);
    assert_eq!(feed.warnings.len(), 1);
}

#[test]
fn an_override_may_come_before_its_series_and_omit_its_start() {
    let feed = parse(&calendar(
        "BEGIN:VEVENT\nUID:s\nRECURRENCE-ID;RANGE=THISANDFUTURE:20270111T140000Z\n\
         SUMMARY:Changed\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:s\nDTSTART;TZID=America/New_York:20270104T090000\nDURATION:PT45M\n\
         RRULE:FREQ=WEEKLY\nSUMMARY:Series\nEND:VEVENT",
    ));
    let changed = titled(&feed, "Changed");
    assert_eq!(
        changed.override_of.as_ref().unwrap().series_id,
        titled(&feed, "Series").id
    );
    assert_eq!(
        changed.time,
        timed(
            date(2027, 1, 11).at(9, 0, 0, 0),
            date(2027, 1, 11).at(9, 45, 0, 0),
            Zone::named("America/New_York")
        )
    );
    assert!(feed.warnings[0].contains("later ones"));
}

#[test]
fn duplicate_uids_keep_the_newest_revision() {
    let event = |sequence, title| {
        format!(
            "BEGIN:VEVENT\nUID:d\nSEQUENCE:{sequence}\nDTSTART:20270101T100000Z\n\
             SUMMARY:{title}\nEND:VEVENT"
        )
    };
    let alone = parse(&calendar(&event(2, "New")));
    let both = parse(&calendar(&[event(2, "New"), event(1, "Old")].join("\n")));
    assert_eq!(both.events, alone.events);
    assert_eq!(both.warnings.len(), 1);
}

#[test]
fn separate_events_that_share_a_uid_are_all_kept() {
    let event = |day| {
        format!("BEGIN:VEVENT\nUID:d\nDTSTART:202701{day}T100000Z\nSUMMARY:{day}\nEND:VEVENT")
    };
    let feed = parse(&calendar(&[event("01"), event("02")].join("\n")));
    let reversed = parse(&calendar(&[event("02"), event("01")].join("\n")));
    assert_eq!(feed.events.len(), 2);
    assert_ne!(feed.events[0].id, feed.events[1].id);
    // The exporter's order must not decide which is which.
    assert_eq!(titled(&feed, "01").id, titled(&reversed, "01").id);
}

#[test]
fn an_event_without_a_uid_gets_a_stable_one() {
    let text = calendar("BEGIN:VEVENT\nDTSTART:20270101T100000Z\nSUMMARY:Anon\nEND:VEVENT");
    let feed = parse(&text);
    assert!(!feed.events[0].uid.is_empty());
    assert_eq!(feed, parse(&text));
    assert_eq!(feed.warnings.len(), 1);
}

#[test]
fn a_zone_that_matches_nothing_is_converted_to_utc() {
    let feed = parse(&calendar(
        "BEGIN:VTIMEZONE\nTZID:Ship Time\nBEGIN:STANDARD\nDTSTART:19700101T000000\n\
         TZOFFSETFROM:+0120\nTZOFFSETTO:+0120\nEND:STANDARD\nEND:VTIMEZONE\n\
         BEGIN:VEVENT\nUID:z\nDTSTART;TZID=Ship Time:20270101T010000\nDURATION:PT1H\nEND:VEVENT",
    ));
    assert_eq!(
        feed.events[0].time,
        timed(
            date(2026, 12, 31).at(23, 40, 0, 0),
            date(2027, 1, 1).at(0, 40, 0, 0),
            Zone::utc()
        )
    );
    assert!(feed.warnings[0].contains("converted its times to UTC"));
}

#[test]
fn a_custom_zone_with_a_fixed_offset_or_a_single_year_is_recognized() {
    let zone_of = |observances: &str| {
        let feed = parse(&calendar(&format!(
            "BEGIN:VTIMEZONE\nTZID:Mine\n{observances}\nEND:VTIMEZONE\n\
             BEGIN:VEVENT\nUID:z\nDTSTART;TZID=Mine:20260701T090000\nEND:VEVENT"
        )));
        feed.events[0].time.start_zone().clone()
    };
    assert_eq!(
        zone_of(
            "BEGIN:STANDARD\nDTSTART:19700101T000000\nTZOFFSETFROM:-0300\nTZOFFSETTO:-0300\n\
             END:STANDARD"
        ),
        Zone::named("Etc/GMT+3")
    );
    assert_eq!(
        zone_of(
            "BEGIN:DAYLIGHT\nDTSTART:20260308T020000\nTZOFFSETFROM:-0600\nTZOFFSETTO:-0500\n\
             END:DAYLIGHT\n\
             BEGIN:STANDARD\nDTSTART:20261101T020000\nTZOFFSETFROM:-0500\nTZOFFSETTO:-0600\n\
             END:STANDARD"
        ),
        Zone::named("America/Chicago")
    );
}

#[test]
fn an_undefined_zone_falls_back_to_the_feeds_zone_and_then_to_floating() {
    let event = "BEGIN:VEVENT\nUID:z\nDTSTART;TZID=Nowhere:20270101T090000\nEND:VEVENT";
    let with_zone = parse(&calendar(&format!("X-WR-TIMEZONE:Asia/Tokyo\n{event}")));
    assert_eq!(
        with_zone.events[0].time.start_zone(),
        &Zone::named("Asia/Tokyo")
    );
    assert_eq!(with_zone.warnings.len(), 1);
    let without = parse(&calendar(event));
    assert_eq!(without.events[0].time.start_zone(), &Zone::Floating);
    assert_eq!(without.warnings.len(), 1);
}

#[test]
fn an_empty_calendar_has_no_events() {
    let feed = parse("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n");
    assert_eq!(feed, ParsedFeed::default());
}

#[test]
fn text_that_is_not_a_calendar_is_an_error() {
    for text in [
        "",
        "   \n",
        "<!DOCTYPE html><html><body>Sign in</body></html>",
        "{\"error\": 404}",
        "BEGIN:VCARD\nFN:Someone\nEND:VCARD",
    ] {
        assert!(
            parse_feed(text, &CalendarId::from("c")).is_err(),
            "{text:?}"
        );
    }
}

#[test]
fn a_malformed_event_is_skipped_and_the_rest_are_kept() {
    let good = "BEGIN:VEVENT\nUID:good\nDTSTART:20270101T100000Z\nSUMMARY:Good\nEND:VEVENT";
    for bad in [
        "BEGIN:VEVENT\nUID:b\nSUMMARY:No start\nEND:VEVENT",
        "BEGIN:VEVENT\nUID:b\nDTSTART:tomorrow\nSUMMARY:Bad start\nEND:VEVENT",
        "BEGIN:VEVENT\nUID:b\nDTSTART:20270230T100000Z\nEND:VEVENT",
        "BEGIN:VEVENT\nUID:b\nDTSTART:99991231T235959Z\nEND:VEVENT",
        "BEGIN:VEVENT\nUID:b\nDTSTART:20270101T100000Z\nDURATION:P999999999D\nEND:VEVENT",
        "BEGIN:VEVENT\nUID:b\nDTSTART:20270101T100000Z\nSUMMARY:Never ends",
    ] {
        let feed = parse(&calendar(&format!("{bad}\n{good}")));
        assert_eq!(feed.events.len(), 1, "{bad}");
        assert_eq!(feed.events[0].title, "Good", "{bad}");
        assert_eq!(feed.warnings.len(), 1, "{bad}: {:?}", feed.warnings);
    }
}

#[test]
fn only_web_addresses_are_kept_as_urls() {
    let read = |line: &str| {
        parse(&one_event(&format!(
            "DTSTART:20270101T100000Z\nSUMMARY:Linked\n{line}"
        )))
    };
    for url in ["https://example.com/a?b=c", "HTTP://example.com/a"] {
        let feed = read(&format!("URL:{url}"));
        assert_eq!(feed.events[0].url.as_deref(), Some(url));
        assert!(feed.warnings.is_empty());
    }
    for url in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "someapp://open?x=https://example.com",
        "data:text/html,hello",
        "example.com/a",
    ] {
        let feed = read(&format!("URL:{url}"));
        assert_eq!(feed.events[0].url, None, "{url}");
        assert_eq!(feed.warnings.len(), 1, "{url}");
        for property in ["X-GOOGLE-CONFERENCE", "CONFERENCE;VALUE=URI", "ATTACH"] {
            let feed = read(&format!("{property}:{url}"));
            assert_eq!(feed.events[0].conference, None, "{property} {url}");
            assert!(feed.events[0].attachments.is_empty(), "{property} {url}");
        }
    }
    assert!(read("URL:").warnings.is_empty());
}

#[test]
fn unreadable_lines_do_not_lose_the_event() {
    let feed = parse(&one_event(
        "DTSTART:20270101T100000Z\n%%% ???\n:\n;\nX-ODD;=;:\nThis line lost its fold\nSUMMARY:Fine",
    ));
    assert_eq!(feed.events[0].title, "Fine");
}

#[test]
fn cutting_a_feed_anywhere_never_panics() {
    for name in ["google.ics", "icloud.ics", "outlook.ics"] {
        let text = fixture(name);
        let whole = parse(&text).events.len();
        for (end, _) in text.char_indices() {
            if let Ok(feed) = parse_feed(&text[..end], &CalendarId::from("c")) {
                assert!(feed.events.len() <= whole);
                // Losing only the final line break loses nothing.
                let is_complete = text[..end].trim_end().ends_with("END:VCALENDAR");
                assert!(
                    is_complete || !feed.warnings.is_empty(),
                    "{name} cut at {end}"
                );
                assert_eq!(feed.truncated, !is_complete, "{name} cut at {end}");
            }
        }
    }
}

#[test]
fn a_complete_feed_is_not_truncated() {
    for name in ["google.ics", "icloud.ics", "outlook.ics", "holidays.ics"] {
        assert!(!parse(&fixture(name)).truncated, "{name}");
    }
    // A bad event is skipped, but nothing is missing from the end.
    let feed = parse(&one_event("SUMMARY:No start"));
    assert!(feed.events.is_empty() && !feed.truncated);
    // Two calendars in one file are both whole.
    let twice = fixture("holidays.ics") + &fixture("icloud.ics");
    assert!(!parse(&twice).truncated);
}

#[test]
fn deep_nesting_is_harmless() {
    let feed = parse(&format!(
        "BEGIN:VCALENDAR\n{}BEGIN:VEVENT\nUID:a\nDTSTART:20270101T100000Z\nEND:VEVENT\n",
        "BEGIN:X-DEEP\n".repeat(200_000)
    ));
    assert_eq!(feed.events.len(), 1);
}

#[test]
fn oversized_fields_are_cut_or_dropped() {
    let long = "é".repeat(ics::MAX_LINE_BYTES);
    let dates = ["20270101T100000Z"; 3].join(",");
    let rule = format!(
        "RRULE:FREQ=DAILY;BYHOUR={}",
        "1,".repeat(ics::MAX_RULE_BYTES)
    );
    let attendees = "ATTENDEE:mailto:a@b.example\n".repeat(ics::MAX_ATTENDEES + 5);
    let feed = parse(&one_event(&format!(
        "DTSTART:20270101T100000Z\nSUMMARY:{long}\nDESCRIPTION:{long}\n{rule}\n{attendees}\
         RDATE:{dates}"
    )));
    let event = &feed.events[0];
    assert!(event.title.len() <= ics::MAX_TEXT_BYTES);
    assert!(event.notes.as_ref().unwrap().len() <= ics::MAX_NOTES_BYTES);
    assert_eq!(event.attendees.len(), ics::MAX_ATTENDEES);
    let recurrence = event.recurrence.as_ref().unwrap();
    assert!(recurrence.rules.is_empty());
    assert_eq!(recurrence.extra_dates.len(), 1);
}

#[test]
fn a_very_large_feed_is_capped_and_read_quickly() {
    let mut body = String::new();
    for index in 0..ics::MAX_EVENTS + 500 {
        body.push_str(&format!(
            "BEGIN:VEVENT\r\nUID:{index}@big.example\r\n\
             DTSTART;TZID=America/New_York:20270104T090000\r\n\
             DTEND;TZID=America/New_York:20270104T100000\r\n\
             RRULE:FREQ=WEEKLY;BYDAY=MO\r\nEXDATE;TZID=America/New_York:20270111T090000\r\n\
             SUMMARY:Event {index}\r\nDESCRIPTION:Some notes with a link https://example.com/{index}\r\n\
             END:VEVENT\r\n"
        ));
    }
    let text = calendar(&body);
    let started = Instant::now();
    let feed = parse(&text);
    let elapsed = started.elapsed();
    println!("{} MB in {elapsed:?}", text.len() / 1_000_000);
    assert_eq!(feed.events.len(), ics::MAX_EVENTS);
    assert!(feed.truncated);
    assert!(
        feed.warnings
            .iter()
            .any(|w| w.contains("ignored the last 500"))
    );
    // Generous, because this is an unoptimized build on a busy machine.
    assert!(elapsed < Duration::from_secs(20), "{elapsed:?}");
}

#[test]
fn warnings_are_capped() {
    let body = "BEGIN:VEVENT\nUID:x\nEND:VEVENT\n".repeat(5_000);
    let feed = parse(&calendar(&body));
    assert!(feed.events.is_empty());
    assert!(feed.warnings.len() < 300);
    assert!(feed.warnings.last().unwrap().contains("more warnings"));
}
