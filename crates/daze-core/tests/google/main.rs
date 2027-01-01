//! Google calendars, from the engine's methods down to the requests that a stand-in for
//! Google gets over HTTP. No test talks to Google itself.

#[path = "../engine_support/mod.rs"]
mod engine_support;
mod fake;

mod calendars;
mod conflicts;
mod guests;
mod mirroring;
mod moving;
mod outbox;
mod reading;
mod signing_in;
mod writing;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use daze_core::engine::{EventDraft, EventExtras, OccurrenceItem, ProblemItem};
use daze_core::model::*;
use daze_core::platform::MemorySecretStore;
use daze_core::recur::EditScope;
use daze_core::store::Store;
use serde_json::{Value, json};

use engine_support::{Bench, wait};
use fake::{CLIENT_ID, Fake, Seen};

/// Google's ID for the user, which is not their address.
const SUB: &str = "100200300";
/// The user's address, and so the ID of their primary calendar.
const ME: &str = "me@example.com";

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("daze-google-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn database(&self) -> PathBuf {
        self.0.join("daze.db")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open(path: &Path, secrets: Arc<MemorySecretStore>, fake: &Fake) -> Bench {
    let store = Store::open(path).unwrap();
    let bench = Bench::with_google(store, secrets, fake.endpoints());
    bench.engine.set_google_client_id(CLIENT_ID).unwrap();
    bench
}

struct Signed {
    bench: Bench,
    fake: Arc<Fake>,
    account: AccountId,
    folder: Folder,
}

impl std::ops::Deref for Signed {
    type Target = Bench;

    fn deref(&self) -> &Bench {
        &self.bench
    }
}

/// A user signed in with an empty primary calendar.
fn signed_in() -> Signed {
    let fake = Arc::new(Fake::start());
    fake.add_user(SUB, ME);
    let folder = Folder::new();
    let bench = open(&folder.database(), Arc::default(), &fake);
    let account = sign_in(&bench, &fake, SUB);
    let signed = Signed {
        bench,
        fake,
        account,
        folder,
    };
    signed.sync();
    signed.fake.take_seen();
    signed
}

fn sign_in(bench: &Bench, fake: &Fake, sub: &str) -> AccountId {
    let request = bench.engine.begin_google_sign_in(None).unwrap();
    let redirect = fake.agree(&request.url, sub);
    let account = wait(bench.engine.complete_google_sign_in(&redirect));
    account.unwrap().id
}

/// An event an hour long in New York, on a day of January 2027.
fn event(id: &str, title: &str, start: &str) -> Value {
    let end = engine_support::civil(start)
        .checked_add(jiff::Span::new().hours(1))
        .unwrap();
    json!({
        "id": id,
        "summary": title,
        "start": { "dateTime": format!("{start}:00-05:00"), "timeZone": "America/New_York" },
        "end": { "dateTime": format!("{end}-05:00"), "timeZone": "America/New_York" },
        "reminders": { "useDefault": true },
    })
}

fn with(mut event: Value, more: Value) -> Value {
    for (name, value) in more.as_object().unwrap() {
        event[name] = value.clone();
    }
    event
}

/// Every Monday from January 4, 2027 at 9.
fn weekly(id: &str, title: &str) -> Value {
    with(
        event(id, title, "2027-01-04T09:00"),
        json!({ "recurrence": ["RRULE:FREQ=WEEKLY"] }),
    )
}

/// One Monday of [`weekly`], as an exception of its own.
fn exception(series: &str, day: &str, more: Value) -> Value {
    let compact = day.replace('-', "");
    let start = format!("{day}T09:00");
    let mut own = with(
        event(&format!("{series}_{compact}T140000Z"), "Changed", &start),
        json!({
            "recurringEventId": series,
            "originalStartTime": {
                "dateTime": format!("{start}:00-05:00"),
                "timeZone": "America/New_York",
            },
        }),
    );
    own = with(own, more);
    own
}

impl Signed {
    /// Sends everything that waits.
    fn send(&self) {
        wait(self.engine.refresh_account(&self.account)).unwrap();
    }

    /// Sends, and then reads the calendar list and every calendar.
    fn sync(&self) {
        self.send();
        for calendar in self.engine.calendars().unwrap() {
            if calendar.source == SourceKind::Google {
                wait(self.engine.refresh_calendar(&calendar.id)).unwrap();
            }
        }
    }

    fn id(&self, remote: &str) -> CalendarId {
        CalendarId::for_provider(&self.account, remote)
    }

    fn event_at(&self, start: &str) -> Event {
        let shown = self.find(start);
        let detail = self.engine.event_detail(&shown.event_id, &shown.key);
        detail.unwrap().event
    }

    fn draft_at(&self, start: &str) -> EventDraft {
        let shown = self.find(start);
        let draft = self.engine.draft_for_editing(&shown.event_id, &shown.key);
        draft.unwrap()
    }

    fn edit(&self, start: &str, scope: EditScope, change: impl FnOnce(&mut EventDraft)) {
        let mut draft = self.draft_at(start);
        change(&mut draft);
        self.engine.save_event(&draft, scope).unwrap();
    }

    fn edit_with(&self, start: &str, extras: EventExtras) {
        let draft = self.draft_at(start);
        let saved = self
            .engine
            .save_event_with(&draft, &extras, EditScope::ThisEvent);
        saved.unwrap();
    }

    fn delete(&self, start: &str, scope: EditScope) {
        let shown = self.find(start);
        self.engine
            .delete_event(&shown.event_id, &shown.key, scope)
            .unwrap();
    }

    /// A draft in a Google calendar.
    fn new_draft(&self, remote: &str, title: &str, start: &str, end: &str) -> EventDraft {
        let mut draft = self.draft(title, engine_support::timed(start, end));
        draft.calendar_id = self.id(remote);
        draft
    }

    /// Requests that change something, since the last time.
    fn writes(&self) -> Vec<Seen> {
        let mut seen = self.fake.take_seen();
        seen.retain(|one| one.method != "GET");
        seen
    }

    /// The only request that changed something.
    fn write(&self) -> Seen {
        let mut writes = self.writes();
        assert_eq!(writes.len(), 1, "{writes:?}");
        writes.remove(0)
    }

    fn problems(&self) -> Vec<ProblemItem> {
        self.engine.sync_problems().unwrap()
    }

    fn unsent(&self) -> u32 {
        self.engine.accounts().unwrap()[0].unsent
    }

    fn january(&self) -> Vec<OccurrenceItem> {
        self.show("2027-01-01", "2027-02-01")
    }

    /// What happens when the app is quit and opened again.
    fn restart(self) -> Self {
        let Self {
            bench,
            fake,
            account,
            folder,
        } = self;
        let (secrets, now) = (bench.secrets.clone(), *bench.now.lock().unwrap());
        drop(bench);
        let bench = open(&folder.database(), secrets, &fake);
        *bench.now.lock().unwrap() = now;
        Self {
            bench,
            fake,
            account,
            folder,
        }
    }
}

/// Method and path of each request, without the start they all share.
fn lines(writes: &[Seen]) -> Vec<String> {
    writes
        .iter()
        .map(|one| format!("{} {}", one.method, one.path))
        .collect()
}

fn later(bench: &Bench, minutes: i64) {
    bench.pass(jiff::SignedDuration::from_mins(minutes));
}
