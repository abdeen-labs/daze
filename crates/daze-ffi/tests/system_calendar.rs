//! The system's calendars, implemented the way Swift implements them.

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

/// 2027-01-05 09:00 in New York, a Tuesday.
const NINE: i64 = 1_799_157_600_000;
const HOUR: i64 = 3_600_000;

/// Has one event, and refuses every change after writing it down.
struct System(Mutex<Vec<SystemEdit>>);

impl System {
    fn event() -> SystemEvent {
        SystemEvent {
            reference: SystemEventRef {
                calendar_id: "home".to_string(),
                local_id: "local".to_string(),
                occurrence_ms: NINE,
                start_ms: NINE,
                end_ms: NINE + HOUR,
            },
            external_id: Some("external".to_string()),
            is_detached: false,
            is_birthday: false,
            title: "Dentist".to_string(),
            location: Some("Main Street".to_string()),
            notes: None,
            url: None,
            all_day: false,
            time_zone: Some("America/New_York".to_string()),
            availability: SystemAvailability::Free,
            is_canceled: false,
            is_tentative: false,
            organizer: None,
            attendees: vec![],
            rules: vec![],
            created_ms: None,
            modified_ms: None,
        }
    }
}

impl SystemCalendarStore for System {
    fn access(&self) -> SystemAccess {
        SystemAccess::Full
    }
    fn calendars(&self) -> Result<Option<Vec<SystemCalendar>>, SystemCalendarError> {
        Ok(Some(vec![SystemCalendar {
            id: "home".to_string(),
            title: "Home".to_string(),
            account: "iCloud".to_string(),
            color: "#112233".to_string(),
            allows_changes: true,
            is_immutable: false,
            is_subscribed: false,
            supports_availability: true,
            is_birthdays: false,
        }]))
    }
    fn occurrences(
        &self,
        _calendar_ids: Vec<String>,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Vec<SystemEvent>, SystemCalendarError> {
        let mut events = vec![Self::event()];
        events.retain(|e| e.reference.start_ms < end_ms && e.reference.end_ms > start_ms);
        Ok(events)
    }
    fn find_by_external_id(&self, id: String) -> Result<Vec<SystemEvent>, SystemCalendarError> {
        Ok(if id == "external" {
            vec![Self::event()]
        } else {
            vec![]
        })
    }
    fn find_by_local_id(&self, _id: String) -> Result<Option<SystemEvent>, SystemCalendarError> {
        Ok(None)
    }
    fn save(&self, edits: Vec<SystemEdit>) -> Result<Vec<SystemEvent>, SystemCalendarError> {
        self.0.lock().unwrap().extend(edits);
        Err(SystemCalendarError::Refused {
            message: "past the next one".to_string(),
        })
    }
    fn remove(&self, _removals: Vec<SystemRemoval>) -> Result<(), SystemCalendarError> {
        Err(SystemCalendarError::NotFound)
    }
    fn create_calendar(&self, _: String, _: String) -> Result<SystemCalendar, SystemCalendarError> {
        Err(SystemCalendarError::ReadOnly {
            message: "no".to_string(),
        })
    }
    fn update_calendar(
        &self,
        _id: String,
        _title: Option<String>,
        _color: Option<String>,
    ) -> Result<(), SystemCalendarError> {
        Ok(())
    }
    fn remove_calendar(&self, _id: String) -> Result<(), SystemCalendarError> {
        Ok(())
    }
}

#[test]
fn system_events_are_shown_and_a_refused_edit_reaches_the_app_as_bad_input() {
    let config = EngineConfig {
        database_path: ":memory:".to_string(),
        device_zone: "America/New_York".to_string(),
        sync_server: None,
    };
    let engine = DazeEngine::open(config, Arc::new(NoSecrets)).unwrap();
    let system = Arc::new(System(Mutex::default()));
    engine.set_system_calendars(system.clone()).unwrap();

    let calendars = engine.calendars().unwrap();
    let home = calendars.iter().find(|one| one.name == "Home").unwrap();
    assert_eq!(home.source, CalendarSource::ICloud);
    let shown = engine.occurrences(NINE, NINE + HOUR).unwrap();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].title, "Dentist");
    assert_eq!((shown[0].start_ms, shown[0].end_ms), (NINE, NINE + HOUR));

    let (id, key) = (shown[0].event_id.clone(), shown[0].key.clone());
    let refused =
        engine.shift_occurrence(id.clone(), key.clone(), 30, 60, EditScope::AllEvents, false);
    assert!(
        matches!(refused, Err(DazeError::InvalidInput { .. })),
        "{refused:?}"
    );
    let edits = system.0.lock().unwrap().clone();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].target, Some(System::event().reference));
    assert_eq!(
        edits[0].changes,
        [SystemChange::Time {
            start_ms: NINE + HOUR / 2,
            end_ms: NINE + 2 * HOUR,
            all_day: false,
            time_zone: Some("America/New_York".to_string()),
        }]
    );
    let gone = engine.delete_event(id, key, EditScope::AllEvents, false);
    assert!(matches!(gone, Err(DazeError::NotFound { .. })), "{gone:?}");
}
