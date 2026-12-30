//! An engine with an in-memory database, secrets, network and clock.
#![allow(dead_code)] // Each test binary uses a different part of this.

pub mod reminders;
pub mod system;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use daze_core::engine::{
    AlertItem, ChangeListener, ChangeSet, Engine, EngineParts, EventDraft, OccurrenceItem, Repeat,
};
use daze_core::google::http::Endpoints;
use daze_core::link::FetchOutcome;
use daze_core::model::*;
use daze_core::platform::{MemorySecretStore, SecretStore};
use daze_core::provider::{BoxFuture, FeedFetcher, LinkSubscription};
use daze_core::recur::EditScope;
use daze_core::store::Store;
use daze_core::{Error, Result};
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

pub const NEW_YORK: &str = "America/New_York";
pub const FEED_URL: &str = "https://feeds.example.com/ical/private-T0KENs3cret/basic.ics";
pub const TOKEN: &str = "private-T0KENs3cret";

pub fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

pub fn civil(text: &str) -> DateTime {
    text.parse().unwrap()
}

pub fn before(minutes: u32) -> AlertSpec {
    AlertSpec::Before { minutes }
}

pub fn on_day(days_before: u32, minute_of_day: u16) -> AlertSpec {
    AlertSpec::OnDay {
        days_before,
        minute_of_day,
    }
}

pub fn timed(start: &str, end: &str) -> EventTime {
    timed_in(start, end, NEW_YORK)
}

pub fn timed_in(start: &str, end: &str, zone: &str) -> EventTime {
    EventTime::Timed {
        start: civil(start),
        start_zone: Zone::named(zone),
        end: civil(end),
        end_zone: Zone::named(zone),
    }
}

pub fn all_day(start: &str, end: &str) -> EventTime {
    EventTime::AllDay {
        start: start.parse().unwrap(),
        end: end.parse().unwrap(),
    }
}

pub fn weekly() -> Repeat {
    Repeat::Rule(RepeatRule {
        frequency: Frequency::Weekly,
        interval: 1,
        weekdays: vec![],
        monthly: MonthlyMode::DayOfMonth,
        end: RepeatEnd::Never,
    })
}

pub fn local(instant: Timestamp, zone: &str) -> String {
    TimeZone::get(zone)
        .unwrap()
        .to_datetime(instant)
        .strftime("%Y-%m-%dT%H:%M")
        .to_string()
}

/// Drives the engine's futures from a thread that isn't part of its runtime.
pub fn wait<T>(future: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(future)
}

/// The validators a fetch was sent.
pub type Request = (Option<String>, Option<String>);

/// Answers fetches from a list, in order.
#[derive(Default)]
pub struct FakeFetcher {
    answers: Mutex<VecDeque<Result<FetchOutcome>>>,
    pub requests: Mutex<Vec<Request>>,
    pub urls: Mutex<Vec<String>>,
    /// How long each fetch takes.
    pub delay: Mutex<Duration>,
    running: AtomicUsize,
    pub most_at_once: AtomicUsize,
}

impl FakeFetcher {
    pub fn answer(&self, answer: Result<FetchOutcome>) {
        self.answers.lock().unwrap().push_back(answer);
    }

    pub fn feed(&self, body: &str) {
        self.feed_tagged(body, None, None);
    }

    pub fn feed_tagged(&self, body: &str, etag: Option<&str>, last_modified: Option<&str>) {
        self.answer(Ok(FetchOutcome::Fetched {
            body: body.to_string(),
            etag: etag.map(str::to_string),
            last_modified: last_modified.map(str::to_string),
        }));
    }

    pub fn last_request(&self) -> Request {
        self.requests.lock().unwrap().last().unwrap().clone()
    }
}

impl FeedFetcher for FakeFetcher {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
        etag: Option<&'a str>,
        last_modified: Option<&'a str>,
    ) -> BoxFuture<'a, Result<FetchOutcome>> {
        Box::pin(async move {
            self.urls.lock().unwrap().push(url.to_string());
            self.requests
                .lock()
                .unwrap()
                .push((etag.map(str::to_string), last_modified.map(str::to_string)));
            let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
            self.most_at_once.fetch_max(running, Ordering::SeqCst);
            let delay = *self.delay.lock().unwrap();
            tokio::time::sleep(delay).await;
            self.running.fetch_sub(1, Ordering::SeqCst);
            self.answers
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Err(Error::Network("no answer was prepared".to_string())))
        })
    }
}

/// Remembers every change it is told about.
#[derive(Default)]
pub struct Recorder {
    pub calls: Mutex<Vec<ChangeSet>>,
}

impl ChangeListener for Recorder {
    fn engine_changed(&self, changes: ChangeSet) {
        self.calls.lock().unwrap().push(changes);
    }
}

impl Recorder {
    /// What arrived since the last call, after giving it time to.
    pub fn take(&self) -> Vec<ChangeSet> {
        std::thread::sleep(Duration::from_millis(200));
        std::mem::take(&mut self.calls.lock().unwrap())
    }
}

pub struct Bench {
    pub engine: Arc<Engine>,
    pub secrets: Arc<MemorySecretStore>,
    pub fetcher: Arc<FakeFetcher>,
    pub now: Arc<Mutex<Timestamp>>,
}

impl Bench {
    /// On January 1, 2027 in New York.
    pub fn new() -> Self {
        Self::with_store(Store::open_in_memory().unwrap())
    }

    pub fn with_store(store: Store) -> Self {
        Self::with_secrets(store, Arc::new(MemorySecretStore::default()))
    }

    pub fn with_secrets(store: Store, secrets: Arc<MemorySecretStore>) -> Self {
        Self::with_google(store, secrets, Endpoints::default())
    }

    pub fn with_google(store: Store, secrets: Arc<MemorySecretStore>, google: Endpoints) -> Self {
        let fetcher = Arc::new(FakeFetcher::default());
        let now = Arc::new(Mutex::new(at("2027-01-01T12:00:00Z")));
        let clock = now.clone();
        let engine = Engine::with_parts(EngineParts {
            store,
            device_zone: NEW_YORK.to_string(),
            secrets: secrets.clone() as Arc<dyn SecretStore>,
            fetcher: fetcher.clone(),
            google,
            clock: Arc::new(move || *clock.lock().unwrap()),
        })
        .unwrap();
        Self {
            engine: Arc::new(engine),
            secrets,
            fetcher,
            now,
        }
    }

    pub fn set_now(&self, text: &str) {
        *self.now.lock().unwrap() = at(text);
    }

    pub fn pass(&self, time: SignedDuration) {
        let mut now = self.now.lock().unwrap();
        *now = now.checked_add(time).unwrap();
    }

    pub fn listen(&self) -> Arc<Recorder> {
        let recorder = Arc::new(Recorder::default());
        self.engine.set_listener(recorder.clone());
        recorder
    }

    /// The calendar made on the first run.
    pub fn personal(&self) -> CalendarId {
        self.engine.calendars().unwrap()[0].id.clone()
    }

    pub fn calendar(&self, id: &CalendarId) -> Calendar {
        let calendars = self.engine.calendars().unwrap();
        calendars.into_iter().find(|c| c.id == *id).unwrap()
    }

    pub fn draft(&self, title: &str, time: EventTime) -> EventDraft {
        let start = at("2027-01-01T15:00:00Z");
        let mut draft = self
            .engine
            .draft_for_new_event(start, start, false)
            .unwrap();
        draft.title = title.to_string();
        draft.time = time;
        draft
    }

    pub fn add(&self, title: &str, time: EventTime) -> EventId {
        let draft = self.draft(title, time);
        self.engine
            .save_event(&draft, EditScope::AllEvents)
            .unwrap()
    }

    pub fn add_weekly(&self, title: &str, time: EventTime) -> EventId {
        let mut draft = self.draft(title, time);
        draft.repeat = weekly();
        self.engine
            .save_event(&draft, EditScope::AllEvents)
            .unwrap()
    }

    /// Occurrences between two UTC midnights.
    pub fn show(&self, from: &str, to: &str) -> Vec<OccurrenceItem> {
        let midnight = |day: &str| at(&format!("{day}T00:00:00Z"));
        self.engine
            .occurrences(Window::new(midnight(from), midnight(to)))
            .unwrap()
    }

    /// Titles with their local starts in New York.
    pub fn list(&self, from: &str, to: &str) -> Vec<String> {
        self.show(from, to)
            .iter()
            .map(|o| format!("{} {}", local(o.start, NEW_YORK), o.title))
            .collect()
    }

    /// The only occurrence that starts at this local time in New York.
    pub fn find(&self, start: &str) -> OccurrenceItem {
        let day = civil(start).date();
        let from = day.yesterday().unwrap().to_string();
        let to = day.tomorrow().unwrap().tomorrow().unwrap().to_string();
        let mut found = self.show(&from, &to);
        found.retain(|o| local(o.start, NEW_YORK) == start);
        assert_eq!(found.len(), 1, "occurrences at {start}");
        found.remove(0)
    }

    pub fn pending(&self, from: &str, to: &str) -> Vec<AlertItem> {
        self.engine.pending_alerts(at(from), at(to), 100).unwrap()
    }

    /// Fire times with titles, in New York.
    pub fn alarms(&self, from: &str, to: &str) -> Vec<String> {
        self.pending(from, to)
            .iter()
            .map(|a| format!("{} {}", local(a.fire_at, NEW_YORK), a.title))
            .collect()
    }

    pub fn subscribe(&self, name: Option<&str>) -> Result<Calendar> {
        let request = LinkSubscription::new(FEED_URL, name, "#123456")?;
        wait(self.engine.subscribe(request))
    }
}
