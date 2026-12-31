//! FFI integration tests exercising the `SystemReminderStore` bridge.

use std::sync::{Arc, Mutex};

use daze_ffi::*;

struct NoSecrets;

impl SecretStore for NoSecrets {
    fn get(&self, _key: String) -> Result<Option<Vec<u8>>, SecretError> {
        Ok(None)
    }
    fn set(&self, _key: String, _value: Vec<u8>) -> Result<(), SecretError> {
        Ok(())
    }
    fn delete(&self, _key: String) -> Result<(), SecretError> {
        Ok(())
    }
}

/// Stub store with a single reminder (due 2027-01-05 09:00 America/New_York with an alarm)
/// that records every `save_reminder` call and returns `Refused`.
struct System(Mutex<Vec<SystemReminderEdit>>);

const NINE: i64 = 1_799_157_600_000;

fn due(day: i32, hour: i32) -> SystemDue {
    SystemDue {
        year: 2027,
        month: 1,
        day,
        time: Some(SystemDueTime {
            hour,
            minute: 0,
            second: 0,
        }),
        time_zone: Some("America/New_York".to_string()),
    }
}

fn dentist() -> SystemReminder {
    SystemReminder {
        id: "dentist".to_string(),
        list_id: "home".to_string(),
        title: "Call the dentist".to_string(),
        notes: Some("Ask about Friday".to_string()),
        url: None,
        due: Some(due(5, 9)),
        priority: 1,
        is_completed: false,
        completed_ms: None,
        rules: vec![],
        alarms_ms: vec![NINE],
    }
}

impl SystemReminderStore for System {
    fn access(&self) -> SystemAccess {
        SystemAccess::Full
    }
    fn lists(&self) -> Result<Vec<SystemReminderList>, SystemCalendarError> {
        Ok(vec![SystemReminderList {
            id: "home".to_string(),
            title: "Home".to_string(),
            color: "#112233".to_string(),
            account_id: "icloud".to_string(),
            account: "iCloud".to_string(),
            allows_changes: true,
        }])
    }
    fn default_list(&self) -> Result<Option<String>, SystemCalendarError> {
        Ok(None)
    }
    fn open_reminders(&self) -> Result<Vec<SystemReminder>, SystemCalendarError> {
        Ok(vec![dentist()])
    }
    fn completed_reminders(&self, _: i64) -> Result<Vec<SystemReminder>, SystemCalendarError> {
        Ok(vec![])
    }
    fn find_reminder(&self, id: String) -> Result<Option<SystemReminder>, SystemCalendarError> {
        Ok((id == "dentist").then(dentist))
    }
    fn save_reminder(
        &self,
        edit: SystemReminderEdit,
    ) -> Result<SystemReminder, SystemCalendarError> {
        self.0.lock().unwrap().push(edit);
        Err(SystemCalendarError::Refused {
            message: "no".to_string(),
        })
    }
    fn remove_reminder(&self, _: String) -> Result<(), SystemCalendarError> {
        Err(SystemCalendarError::NotFound)
    }
}

#[test]
fn a_moved_reminder_reaches_the_system_as_components_and_alarms() {
    let config = EngineConfig {
        database_path: ":memory:".to_string(),
        device_zone: "America/Los_Angeles".to_string(),
        sync_server: None,
    };
    let engine = DazeEngine::open(config, Arc::new(NoSecrets)).unwrap();
    let system = Arc::new(System(Mutex::default()));
    engine.set_system_reminders(system.clone());

    let on = |day| LocalDate {
        year: 2027,
        month: 1,
        day,
    };
    let shown = engine.reminders(on(5), on(6)).unwrap();
    assert_eq!(shown.len(), 1);
    let at = |day, hour| ReminderDueView::At {
        time: LocalDateTime {
            year: 2027,
            month: 1,
            day,
            hour,
            minute: 0,
        },
    };
    assert_eq!(shown[0].due, Some(at(5, 6)));
    assert_eq!(shown[0].due_ms, Some(NINE));
    assert_eq!(shown[0].priority, ReminderPriorityView::High);

    let (id, key) = (shown[0].id.clone(), shown[0].key.clone());
    let refused = engine.reschedule_reminder(id, key, at(7, 7));
    assert!(
        matches!(refused, Err(DazeError::InvalidInput { .. })),
        "{refused:?}"
    );
    let edits = system.0.lock().unwrap().clone();
    assert_eq!(
        edits,
        [SystemReminderEdit {
            id: Some("dentist".to_string()),
            changes: vec![
                SystemReminderChange::Due {
                    due: Some(due(7, 10))
                },
                SystemReminderChange::RemoveAlarm { ms: NINE },
                SystemReminderChange::AddAlarm {
                    ms: NINE + 49 * 3_600_000
                },
            ],
        }]
    );
}
