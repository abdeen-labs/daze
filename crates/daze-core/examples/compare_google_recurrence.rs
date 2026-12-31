//! Compares Daze's expansion of repeating events with Google's own, on a real calendar.
//!
//! It only reads. For every repeating event in a calendar it asks Google for the occurrences
//! (`events.instances`), works them out with `daze_core::recur`, and prints where they differ.
//!
//! ```sh
//! read -rs DAZE_GOOGLE_ACCESS_TOKEN && export DAZE_GOOGLE_ACCESS_TOKEN
//! cargo run -p daze-core --example compare_google_recurrence
//! ```
//!
//! The access token needs the scope `https://www.googleapis.com/auth/calendar.events.readonly`
//! and is good for an hour. It is never printed. These are optional:
//!
//! - `DAZE_GOOGLE_CALENDAR`: the calendar's ID. The primary calendar otherwise.
//! - `DAZE_FROM` and `DAZE_TO`: dates such as `2026-01-01`. Otherwise from a year ago to two
//!   years ahead, which has several clock changes in it.
//!
//! # What to have in the calendar
//!
//! Each series that touches one of these is marked in the output, and the end of the output
//! says which of them nothing in the calendar touched. Make those on Google's site, or import
//! them from a file where the site can't make them, in a calendar kept for this:
//!
//! 1. *Gap or overlap*: daily at 02:30 (and one at 01:30) in New York, across March and
//!    November.
//! 2. *Unmatched start*: a rule that its own start doesn't match, with an end after a number
//!    of times. Import `DTSTART` on a Tuesday with `RRULE:FREQ=WEEKLY;BYDAY=MO;COUNT=3`.
//! 3. *Date-only end*: import a timed series with `UNTIL=20270315` and no time.
//! 4. *Overnight on a clock change*: daily from 23:00 to 07:00 across March and November.
//! 5. *Exceptions after a split*: change one occurrence, then choose "this and following" for
//!    an earlier one. Exceptions that belong to no occurrence of their series are listed.
//!
//! Two more questions are about what an edit does, which reading can't answer: how "all
//! events" moves one day of a weekly rule with several days, and which occurrence is left when
//! an event stops repeating. Make the edit in Daze and the same one on Google's site, on two
//! copies of a series, and compare the two calendars by eye.

use std::collections::BTreeMap;
use std::process::ExitCode;

use daze_core::google::event::{Palette, Reader, is_cancelled, read_key, series_of, text};
use daze_core::google::http::{ApiError, Body, Endpoints, Http};
use daze_core::model::{
    Calendar, CalendarId, Capabilities, Event, EventTime, OccurrenceKey, SourceKind, Window,
};
use daze_core::recur;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use reqwest::{Method, Url};
use serde_json::Value;

const BEHAVIORS: [&str; 5] = [
    "gap or overlap",
    "unmatched start with a count",
    "date-only end of a timed series",
    "overnight on a clock change",
    "exceptions that match no occurrence",
];

struct Google {
    http: Http,
    token: String,
    calendar: String,
}

impl Google {
    /// Every page of a listing: its items, and the calendar's zone.
    async fn list(
        &self,
        path: &[&str],
        query: &[(&str, &str)],
    ) -> Result<(Vec<Value>, Option<String>), String> {
        let mut items = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut url = Url::parse(&self.http.endpoints.api).map_err(|e| e.to_string())?;
            url.path_segments_mut()
                .map_err(|()| "the address can't have a path")?
                .extend(["calendars", &self.calendar, "events"])
                .extend(path);
            url.query_pairs_mut()
                .append_pair("maxResults", "2500")
                .extend_pairs(query)
                .extend_pairs(page.as_deref().map(|page| ("pageToken", page)));
            let answer = self
                .http
                .send(Method::GET, url, Some(&self.token), None, Body::None)
                .await
                .and_then(|answer| answer.into_result())
                .map_err(|error| match error {
                    ApiError::SignIn => "Google refused the access token.".to_string(),
                    error => error.sentence().to_string(),
                })?;
            items.extend(answer["items"].as_array().cloned().unwrap_or_default());
            page = text(&answer["nextPageToken"]);
            if page.is_none() {
                return Ok((items, text(&answer["timeZone"])));
            }
        }
    }
}

fn date(name: &str, otherwise: Date) -> Result<Date, String> {
    match std::env::var(name) {
        Ok(text) => text.parse().map_err(|_| format!("{name} isn't a date")),
        Err(_) => Ok(otherwise),
    }
}

fn plain_calendar(id: &str) -> Calendar {
    Calendar {
        id: CalendarId(id.to_string()),
        source: SourceKind::Google,
        account_id: None,
        remote_id: Some(id.to_string()),
        name: String::new(),
        color: String::new(),
        visible: true,
        sort_order: 0,
        default_alerts: None,
        muted: false,
        link: None,
        google: None,
        capabilities: Capabilities::for_source(SourceKind::Google),
    }
}

type Times = BTreeMap<OccurrenceKey, (Timestamp, Timestamp)>;

fn in_zone(instant: Timestamp, zone: &TimeZone) -> String {
    let local = zone.to_datetime(instant).strftime("%a %Y-%m-%d %H:%M");
    format!("{local} ({})", zone.to_offset(instant))
}

/// Which of [`BEHAVIORS`] a series can say something about, by its place in the list.
fn touched(series: &Event, ours: &Times) -> Vec<usize> {
    let mut touched = Vec::new();
    let EventTime::Timed {
        start, start_zone, ..
    } = &series.time
    else {
        return touched;
    };
    let zone = start_zone.resolve(&TimeZone::UTC).unwrap_or(TimeZone::UTC);
    let is_odd = |day: Date| {
        zone.to_ambiguous_timestamp(day.to_datetime(start.time()))
            .is_ambiguous()
    };
    let mut days = ours
        .values()
        .map(|(start, _)| zone.to_datetime(*start).date());
    if days.any(is_odd) {
        touched.push(0);
    }
    let rules = series.recurrence.iter().flat_map(|one| &one.rules);
    for rule in rules {
        let part = |name: &str| {
            rule.split(';')
                .find_map(|part| part.strip_prefix(name)?.strip_prefix('='))
        };
        let first = ours.values().next().map(|(start, _)| *start);
        let own = zone.to_timestamp(*start).ok();
        if part("COUNT").is_some() && part("BYDAY").is_some() && first == own {
            let day = &start.date().strftime("%a").to_string().to_uppercase()[..2];
            if part("BYDAY").is_some_and(|days| !days.contains(day)) {
                touched.push(1);
            }
        }
        if part("UNTIL").is_some_and(|until| !until.contains('T')) {
            touched.push(2);
        }
    }
    let crosses = |(start, end): &(Timestamp, Timestamp)| {
        zone.to_datetime(*start).date() != zone.to_datetime(*end).date()
            && zone.to_offset(*start) != zone.to_offset(*end)
    };
    if ours.values().any(crosses) {
        touched.push(3);
    }
    touched
}

async fn compare() -> Result<bool, String> {
    let token = std::env::var("DAZE_GOOGLE_ACCESS_TOKEN")
        .map_err(|_| "Set DAZE_GOOGLE_ACCESS_TOKEN; see the top of this file.")?;
    let calendar = std::env::var("DAZE_GOOGLE_CALENDAR").unwrap_or_else(|_| "primary".to_string());
    let today = TimeZone::UTC.to_datetime(Timestamp::now()).date();
    let from = date("DAZE_FROM", today - 1.year())?;
    let to = date("DAZE_TO", today + 2.years())?;
    let midnight = |day: Date| TimeZone::UTC.to_timestamp(day.at(0, 0, 0, 0));
    let window = Window::new(
        midnight(from).map_err(|e| e.to_string())?,
        midnight(to).map_err(|e| e.to_string())?,
    );
    let google = Google {
        http: Http::new(Endpoints::default()),
        token: token.trim().to_string(),
        calendar,
    };
    let (resources, zone) = google.list(&[], &[]).await?;
    let zone = zone
        .and_then(|name| TimeZone::get(&name).ok())
        .unwrap_or(TimeZone::UTC);
    let calendar = plain_calendar(&google.calendar);
    let palette = Palette::new();
    let reader = Reader {
        calendar: &calendar,
        palette: &palette,
    };
    let (from, to) = (window.start.to_string(), window.end.to_string());

    let (mut same, mut different, mut seen) = (0, 0, [false; BEHAVIORS.len()]);
    for resource in &resources {
        let Some(id) = text(&resource["id"]) else {
            continue;
        };
        if is_cancelled(resource) || !resource["recurrence"].is_array() {
            continue;
        }
        let title = text(&resource["summary"]).unwrap_or_else(|| "(no title)".to_string());
        let Some(series) = reader.event(resource, None) else {
            println!("DIFFERENT  {title}: Daze can't read it");
            different += 1;
            continue;
        };
        let overrides: Vec<Event> = resources
            .iter()
            .filter(|one| series_of(one) == Some(&id))
            .filter_map(|one| reader.event(one, None))
            .collect();
        let expanded = match recur::expand(&series, &overrides, window, &zone) {
            Ok(expanded) => expanded,
            Err(error) => {
                println!("DIFFERENT  {title}: {error}");
                different += 1;
                continue;
            }
        };
        let ours: Times = expanded
            .into_iter()
            .map(|one| (one.key, (one.start, one.end)))
            .collect();
        let query = [("timeMin", from.as_str()), ("timeMax", to.as_str())];
        let (instances, _) = google.list(&[&id, "instances"], &query).await?;
        let mut theirs = Times::new();
        for instance in instances.iter().filter(|one| !is_cancelled(one)) {
            // Straight from the text: a wall-clock time can't say which of two it means.
            let at = |name: &str| match instance[name]["date"].as_str() {
                Some(day) => zone
                    .to_timestamp(day.parse::<Date>().ok()?.at(0, 0, 0, 0))
                    .ok(),
                None => instance[name]["dateTime"].as_str()?.parse().ok(),
            };
            let times = at("start").zip(at("end"));
            if let (Some(key), Some(times)) = (read_key(&instance["originalStartTime"]), times) {
                theirs.insert(key, times);
            }
        }

        let mut touches = touched(&series, &ours);
        let mut lines = Vec::new();
        for one in &overrides {
            // Every one that isn't cancelled has a place in the series, unless the series was
            // cut short after it was made.
            let key = one.override_of.as_ref().map(|of| &of.key);
            if let Some(key) = key.filter(|key| !one.is_cancelled() && !ours.contains_key(key)) {
                let theirs = theirs.contains_key(key);
                lines.push(format!("exception for {key}: Google shows it: {theirs}"));
                touches.push(4);
            }
        }
        let mut is_same = true;
        let mut keys: Vec<&OccurrenceKey> = ours.keys().chain(theirs.keys()).collect();
        keys.sort();
        keys.dedup();
        for key in keys {
            let show = |times: Option<&(Timestamp, Timestamp)>| match times {
                Some((start, end)) => {
                    format!("{} to {}", in_zone(*start, &zone), in_zone(*end, &zone))
                }
                None => "nothing".to_string(),
            };
            if ours.get(key) != theirs.get(key) {
                is_same = false;
                lines.push(format!("{key}: Daze {}", show(ours.get(key))));
                lines.push(format!("{key}: Google {}", show(theirs.get(key))));
            }
        }
        let names: Vec<&str> = touches.iter().map(|at| BEHAVIORS[*at]).collect();
        for at in touches {
            seen[at] = true;
        }
        let word = if is_same { "same     " } else { "DIFFERENT" };
        println!(
            "{word}  {title}: {} occurrences {}",
            theirs.len(),
            if names.is_empty() {
                String::new()
            } else {
                format!("[{}]", names.join(", "))
            }
        );
        if !lines.is_empty() {
            println!("           {}", resource["recurrence"]);
            for line in lines {
                println!("           {line}");
            }
        }
        if is_same {
            same += 1;
        } else {
            different += 1;
        }
    }
    println!("\n{same} series are the same, {different} are different.");
    for (name, seen) in BEHAVIORS.iter().zip(seen) {
        if !seen {
            println!("Nothing in this calendar shows: {name}.");
        }
    }
    Ok(different == 0)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match compare().await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::from(2)
        }
    }
}
