//! The exported interface, called the way Swift calls it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use daze_ffi::*;

#[derive(Default)]
struct Keychain(Mutex<HashMap<String, Vec<u8>>>);

impl SecretStore for Keychain {
    fn get(&self, key: String) -> Result<Option<Vec<u8>>, SecretError> {
        Ok(self.0.lock().unwrap().get(&key).cloned())
    }

    fn set(&self, key: String, value: Vec<u8>) -> Result<(), SecretError> {
        self.0.lock().unwrap().insert(key, value);
        Ok(())
    }

    fn delete(&self, key: String) -> Result<(), SecretError> {
        self.0.lock().unwrap().remove(&key);
        Ok(())
    }
}

struct Listener(Mutex<Sender<ChangeSet>>);

impl EngineListener for Listener {
    fn engine_changed(&self, changes: ChangeSet) {
        let _ = self.0.lock().unwrap().send(changes);
    }
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("daze-ffi-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn open(&self, keychain: Arc<Keychain>) -> Arc<DazeEngine> {
        let config = EngineConfig {
            database_path: self.0.join("daze.db").to_str().unwrap().to_string(),
            device_zone: "America/New_York".to_string(),
            sync_server: None,
        };
        DazeEngine::open(config, keychain).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wait<T>(future: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(future)
}

/// 2038-01-05 09:00 in New York. Far enough ahead that its alerts are still to come, because
/// the engine uses the real clock.
const NINE: i64 = 2_146_312_800_000;
const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;

#[test]
fn a_draft_is_saved_shown_edited_and_still_there_after_reopening() {
    let folder = Folder::new("draft");
    let keychain = Arc::new(Keychain::default());
    let engine = folder.open(keychain.clone());
    let (sender, changes) = channel();
    engine.set_listener(Arc::new(Listener(Mutex::new(sender))));

    let work = engine
        .create_local_calendar("Work".to_string(), "#FF0000".to_string())
        .unwrap();
    assert_eq!(work.source, CalendarSource::Local);
    assert!(work.capabilities.edit_events && !work.capabilities.guests);
    let heard = changes.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(heard.calendars);

    let mut draft = engine.draft_for_new_event(NINE, NINE, false).unwrap();
    assert_eq!(
        draft.time,
        EventTimeView::Timed {
            start: LocalDateTime {
                year: 2038,
                month: 1,
                day: 5,
                hour: 9,
                minute: 0
            },
            start_zone: Some("America/New_York".to_string()),
            end: LocalDateTime {
                year: 2038,
                month: 1,
                day: 5,
                hour: 10,
                minute: 0
            },
            end_zone: Some("America/New_York".to_string()),
        }
    );
    draft.title = "Standup".to_string();
    draft.calendar_id = work.id.clone();
    draft.alerts = Some(vec![AlertSpecView::Before { minutes: 15 }]);
    draft.repeat = RepeatView::Rule {
        rule: RepeatRuleView {
            frequency: FrequencyView::Weekly,
            interval: 1,
            weekdays: vec![WeekdayView::Tuesday],
            monthly: MonthlyModeView::DayOfMonth,
            end: RepeatEndView::Count { occurrences: 3 },
        },
    };
    let id = engine
        .save_event(draft.clone(), EditScope::AllEvents)
        .unwrap();
    drop(engine);

    let engine = folder.open(keychain);
    let shown = engine.occurrences(NINE - DAY, NINE + 60 * DAY).unwrap();
    let starts: Vec<i64> = shown.iter().map(|o| o.start_ms).collect();
    assert_eq!(starts, [NINE, NINE + 7 * DAY, NINE + 14 * DAY]);
    let first = &shown[0];
    assert_eq!(
        (first.event_id.as_str(), first.title.as_str()),
        (id.as_str(), "Standup")
    );
    assert!(first.is_recurring && first.can_edit);

    let detail = engine.event_detail(id.clone(), first.key.clone()).unwrap();
    assert_eq!(detail.repeat, draft.repeat);
    let EventTimeView::Timed {
        start, start_zone, ..
    } = draft.time.clone()
    else {
        panic!("a timed draft");
    };
    let later = engine.event_detail(id.clone(), shown[2].key.clone());
    assert_eq!(
        later.unwrap().series_start,
        Some(SeriesStartView::Timed {
            start,
            zone: start_zone
        })
    );
    assert_eq!(detail.time, draft.time);
    assert_eq!(
        detail.effective_alerts,
        [AlertSpecView::Before { minutes: 15 }]
    );
    let alerts = engine.pending_alerts(NINE - DAY, NINE + DAY, 10).unwrap();
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].fire_at_ms, NINE - 15 * MINUTE);
    assert!(engine.mark_alert_delivered(alerts[0].id.clone()).unwrap());
    assert!(!engine.mark_alert_delivered(alerts[0].id.clone()).unwrap());
    assert_eq!(
        engine.pending_alerts(NINE - DAY, NINE + DAY, 10).unwrap(),
        []
    );

    let key = first.key.clone();
    engine
        .shift_occurrence(id.clone(), key.clone(), 30, 30, EditScope::ThisEvent)
        .unwrap();
    let moved = &engine.occurrences(NINE, NINE + DAY).unwrap()[0];
    assert_eq!(moved.start_ms, NINE + 30 * MINUTE);
    assert!(moved.is_override && moved.key == key && moved.id == first.id);
}

#[test]
fn alert_settings_come_back_as_they_were_saved() {
    let folder = Folder::new("alerts");
    let engine = folder.open(Arc::default());
    let defaults = AlertDefaultsView {
        timed: vec![AlertSpecView::Before { minutes: 60 }],
        all_day: vec![AlertSpecView::OnDay {
            days_before: 1,
            minute_of_day: 540,
        }],
    };
    engine.set_app_alert_defaults(defaults.clone()).unwrap();
    let calendar = engine.calendars().unwrap().remove(0);
    let mut rule = AlertRuleView {
        id: String::new(),
        name: "Travel".to_string(),
        enabled: true,
        calendar_ids: Some(vec![calendar.id]),
        conditions: vec![
            ConditionView::AllDay { value: false },
            ConditionView::HasGuests { value: true },
            ConditionView::HasLocation { value: true },
            ConditionView::HasVideoLink { value: false },
            ConditionView::Rsvp {
                statuses: vec![RsvpView::Accepted, RsvpView::Tentative],
            },
            ConditionView::EventType {
                types: vec![EventTypeView::FocusTime],
            },
            ConditionView::TitleContains {
                text: "trip".to_string(),
            },
            ConditionView::Duration {
                comparison: ComparisonView::AtLeast,
                minutes: 30,
            },
            ConditionView::TimeOfDay {
                from_minute: 1320,
                to_minute: 360,
            },
        ],
        action: RuleActionView::Add,
        alerts: vec![AlertSpecView::Before { minutes: 120 }],
    };
    rule.id = engine.save_alert_rule(rule.clone()).unwrap();
    let settings = engine.alert_settings().unwrap();
    assert_eq!(settings.app_defaults, defaults);
    assert_eq!(settings.rules, [rule]);
}

#[test]
fn failures_arrive_as_the_right_kind_of_error() {
    let folder = Folder::new("errors");
    let engine = folder.open(Arc::default());
    let is_input = |error: DazeError| matches!(error, DazeError::InvalidInput { .. });

    let bad = engine.create_local_calendar("Work".to_string(), "red".to_string());
    assert!(is_input(bad.unwrap_err()));
    assert!(is_input(
        engine.set_device_zone("Mars/Base".to_string()).unwrap_err()
    ));
    assert!(is_input(
        engine
            .event_detail("x".to_string(), "?".to_string())
            .unwrap_err()
    ));
    let missing = engine.event_detail("x".to_string(), "20380105".to_string());
    assert!(matches!(missing, Err(DazeError::NotFound { .. })));

    let refused = |draft: &EventDraft| match engine.save_event(draft.clone(), EditScope::AllEvents)
    {
        Err(DazeError::InvalidInput { field, .. }) => field,
        other => panic!("{other:?}"),
    };
    let mut draft = engine.draft_for_new_event(NINE, NINE + DAY, true).unwrap();
    draft.time = EventTimeView::AllDay {
        start: LocalDate {
            year: 2038,
            month: 2,
            day: 30,
        },
        end: LocalDate {
            year: 2038,
            month: 3,
            day: 1,
        },
    };
    assert_eq!(refused(&draft), DraftField::Time);
    draft.time = EventTimeView::AllDay {
        start: LocalDate {
            year: 2038,
            month: 2,
            day: 3,
        },
        end: LocalDate {
            year: 2038,
            month: 2,
            day: 1,
        },
    };
    assert_eq!(refused(&draft), DraftField::Time);
    draft.time = EventTimeView::AllDay {
        start: LocalDate {
            year: 2038,
            month: 2,
            day: 3,
        },
        end: LocalDate {
            year: 2038,
            month: 2,
            day: 4,
        },
    };
    draft.alerts = Some(vec![AlertSpecView::OnDay {
        days_before: 0,
        minute_of_day: 70_000,
    }]);
    assert_eq!(refused(&draft), DraftField::Alerts);
    draft.alerts = None;
    draft.repeat = RepeatView::Rule {
        rule: RepeatRuleView {
            frequency: FrequencyView::Daily,
            interval: 1,
            weekdays: vec![],
            monthly: MonthlyModeView::DayOfMonth,
            end: RepeatEndView::Until {
                date: LocalDate {
                    year: 2038,
                    month: 2,
                    day: 30,
                },
            },
        },
    };
    assert_eq!(refused(&draft), DraftField::Repeat);

    // A window that reaches past the end of time is fine.
    assert_eq!(engine.occurrences(i64::MIN, i64::MAX).unwrap(), []);
    assert_eq!(engine.pending_alerts(NINE, i64::MAX, 10).unwrap(), []);
}

/// Nothing listens on port 9 of this machine, so no other machine is contacted.
#[test]
fn a_failed_subscription_says_only_what_to_show() {
    let folder = Folder::new("subscribe");
    let engine = folder.open(Arc::default());
    let url = "https://127.0.0.1:9/secret-token.ics".to_string();
    let failed = wait(engine.subscribe_link_calendar(url, None, "#123456".to_string()));
    let message = "The calendar's server couldn't be reached.".to_string();
    assert_eq!(failed.unwrap_err(), DazeError::Network { message });
}

/// These fail before any request is sent, so they need no network.
#[test]
fn network_calls_can_be_awaited_from_any_thread() {
    let folder = Folder::new("async");
    let engine = folder.open(Arc::default());
    let local = engine.calendars().unwrap().remove(0).id;
    wait(engine.refresh_calendar(local)).unwrap();
    assert_eq!(wait(engine.refresh_due_calendars()).unwrap(), 0);
    let missing = wait(engine.refresh_calendar("gone".to_string()));
    assert!(matches!(missing, Err(DazeError::NotFound { .. })));
    let bad = engine.subscribe_link_calendar("nonsense".to_string(), None, "#123456".to_string());
    assert!(matches!(wait(bad), Err(DazeError::InvalidInput { .. })));
}

#[test]
fn all_day_drafts_and_the_missing_calendar_behave_as_documented() {
    let folder = Folder::new("all-day");
    let engine = folder.open(Arc::default());
    let midnight = NINE - 9 * 60 * MINUTE;
    for days in [1, 3] {
        let draft = engine
            .draft_for_new_event(midnight, midnight + days * DAY, true)
            .unwrap();
        let day = |day| LocalDate {
            year: 2038,
            month: 1,
            day,
        };
        let expected = EventTimeView::AllDay {
            start: day(5),
            end: day(5 + i32::try_from(days).unwrap()),
        };
        assert_eq!(draft.time, expected);
    }
    let only = engine.calendars().unwrap().remove(0).id;
    engine.delete_calendar(only).unwrap();
    let draft = engine.draft_for_new_event(NINE, NINE, false);
    assert!(matches!(draft, Err(DazeError::NotFound { .. })));
}

#[test]
fn a_google_sign_in_that_is_declined_comes_back_as_something_the_user_did() {
    let folder = Folder::new("google");
    let engine = folder.open(Arc::default());
    let begun = engine.begin_google_sign_in(None);
    assert!(
        matches!(begun, Err(DazeError::InvalidInput { .. })),
        "no client ID yet"
    );

    let id = "123-abc.apps.googleusercontent.com".to_string();
    engine.set_google_client_id(id).unwrap();
    let request = engine.begin_google_sign_in(None).unwrap();
    let (_, state) = request.url.split_once("&state=").unwrap();
    let state = state.split('&').next().unwrap();
    let scheme = request.callback_scheme;
    let redirect = format!("{scheme}:/oauth2redirect?state={state}&error=access_denied");
    let ended = wait(engine.complete_google_sign_in(redirect));
    let Err(DazeError::InvalidInput { message, .. }) = ended else {
        panic!("{ended:?}")
    };
    assert!(message.contains("canceled"), "{message}");
}

#[test]
fn without_a_server_there_is_no_account_to_speak_of() {
    let folder = Folder::new("no-server");
    let engine = folder.open(Arc::default());
    assert_eq!(engine.sync_state().phase, SyncPhase::Off);
    assert!(matches!(
        engine.draft_recovery_key(),
        Err(SyncError::NoServer)
    ));
    assert_eq!(wait(engine.sync_now()), Err(SyncError::NoServer));
}

#[test]
fn an_account_is_created_only_with_a_recovery_key_that_was_written_down() {
    let folder = Folder::new("account");
    let config = |host: &str| EngineConfig {
        database_path: folder.0.join("daze.db").to_str().unwrap().to_string(),
        device_zone: "America/New_York".to_string(),
        sync_server: Some(SyncServerConfig {
            host: host.to_string(),
            device: DeviceKind::Mac,
        }),
    };
    let keychain = Arc::new(Keychain::default());
    let wrong = DazeEngine::open(config("https://example.com/"), keychain.clone());
    assert!(matches!(wrong, Err(DazeError::InvalidInput { .. })));

    // Nothing listens there.
    let engine = DazeEngine::open(config("127.0.0.1:1"), keychain.clone()).unwrap();
    assert_eq!(engine.sync_state().phase, SyncPhase::NoAccount);
    let key = engine.draft_recovery_key().unwrap();
    let text = key.text();
    let groups: Vec<&str> = text.split('-').collect();
    let asked = key.groups_to_confirm();
    let [first, second] = [asked[0], asked[1]].map(|group| groups[group as usize].to_string());
    let wrong = key.confirm(second.clone(), first.clone());
    assert_eq!(wrong.err(), Some(SyncError::RecoveryKeyMismatch));
    let written = key.confirm(first.to_lowercase(), second).unwrap();
    let created = wait(engine.create_sync_account(None, "Mac".to_string(), written));
    assert_eq!(created, Err(SyncError::Offline));
    assert_eq!(engine.sync_state().phase, SyncPhase::SettingUp);

    // The calendar works as ever, and so do its alerts.
    let mut draft = engine.draft_for_new_event(NINE, NINE, false).unwrap();
    draft.title = "Standup".to_string();
    engine.save_event(draft, EditScope::AllEvents).unwrap();
    let alerts = engine.pending_alerts(NINE - DAY, NINE, 10).unwrap();
    assert_eq!(alerts.len(), 1);
    assert!(engine.mark_alert_delivered(alerts[0].id.clone()).unwrap());

    drop(engine);
    let again = DazeEngine::open(config("127.0.0.1:1"), keychain).unwrap();
    assert_eq!(again.sync_state().phase, SyncPhase::SettingUp);
}

#[test]
fn the_extension_gets_an_error_for_a_push_it_cannot_open() {
    let opened = open_pushed_alert(b"{\"aps\":{}}".to_vec(), Arc::new(Keychain::default()));
    assert!(opened.is_err());
}
