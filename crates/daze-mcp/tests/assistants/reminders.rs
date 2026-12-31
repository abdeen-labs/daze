//! Reminder tool tests (lists are opt-in per list).

use std::sync::Arc;

use daze_core::platform::{SystemAccess, SystemFrequency, SystemReminder, SystemRule};
use daze_mcp::Access;
use serde_json::{Value, json};

use super::engine_support::reminders::{FakeReminders, due_at, due_on, reminder, reminder_bench};
use super::engine_support::system::weekly_rule;
use super::{Daze, text};

/// Starts on Tuesday, January 5, 2027 at 12:00 America/New_York with both lists shared.
fn shared() -> (Daze, Arc<FakeReminders>) {
    let (bench, system) = reminder_bench();
    let daze = Daze::on(bench);
    for list in ["home", "work"] {
        daze.assistants
            .set_reminder_list_shared(list, true)
            .unwrap();
    }
    (daze, system)
}

/// Inserts a reminder into the fake Reminders store and notifies the engine.
fn add(daze: &Daze, system: &FakeReminders, reminder: SystemReminder) {
    system.add(reminder);
    daze.engine.system_reminders_changed();
}

fn daily(id: &str) -> SystemReminder {
    let rule = SystemRule {
        frequency: SystemFrequency::Daily,
        ..weekly_rule()
    };
    SystemReminder {
        rules: vec![rule],
        ..reminder(id, Some(due_on("2027-01-05")), None)
    }
}

fn titles(answer: &Value) -> Vec<String> {
    let reminders = answer["reminders"].as_array().unwrap();
    reminders.iter().map(|one| text(&one["title"])).collect()
}

#[test]
fn reminders_stay_private_until_the_user_shares_them() {
    let (bench, system) = reminder_bench();
    system.add(reminder("Secret", Some(due_on("2027-01-05")), None));
    let daze = Daze::on(bench);
    let mut client = daze.client(Access::Edit);
    let offered = |client: &mut super::Client| {
        let tools = client.tools();
        tools
            .iter()
            .any(|tool| text(&tool["name"]).contains("reminder"))
    };
    assert!(!offered(&mut client));
    for (tool, arguments) in [
        ("list_reminders", json!({})),
        ("search_reminders", json!({"query": "Secret"})),
        ("create_reminder", json!({"title": "New"})),
        ("complete_reminder", json!({"id": "Secret@2027-01-05"})),
    ] {
        let refusal = client.call(tool, arguments).unwrap_err();
        assert!(
            refusal.contains("No reminder lists are shared"),
            "{refusal}"
        );
    }
    assert!(system.take_changes().is_empty());

    daze.assistants
        .set_reminder_list_shared("home", true)
        .unwrap();
    assert!(offered(&mut client));
    assert_eq!(titles(&client.ok("list_reminders", json!({}))), ["Secret"]);

    daze.assistants
        .set_reminder_list_shared("home", false)
        .unwrap();
    assert!(client.call("list_reminders", json!({})).is_err());
}

#[test]
fn what_is_due_is_listed_with_what_an_assistant_needs() {
    let (daze, system) = shared();
    add(&daze, &system, reminder("Undated", None, None));
    let nine = due_at("2027-01-05", 9, 0, Some("America/New_York"));
    add(&daze, &system, reminder("This morning", Some(nine), None));
    add(
        &daze,
        &system,
        reminder("Today", Some(due_on("2027-01-05")), None),
    );
    add(
        &daze,
        &system,
        reminder("Late", Some(due_on("2027-01-03")), None),
    );
    add(
        &daze,
        &system,
        reminder("Friday", Some(due_on("2027-01-08")), None),
    );
    let mut client = daze.client(Access::View);

    let now = client.ok("list_reminders", json!({}));
    assert_eq!(titles(&now), ["Late", "Today", "This morning", "Undated"]);
    let overdue: Vec<_> = now["reminders"].as_array().unwrap().iter().collect();
    assert_eq!(overdue[0]["is_overdue"], true);
    assert_eq!(overdue[0]["due"], "2027-01-03");
    assert!(overdue[1].get("is_overdue").is_none());
    assert_eq!(overdue[2]["is_overdue"], true);
    assert_eq!(overdue[2]["due"], "2027-01-05T09:00");
    assert_eq!(overdue[2]["list"], "Home");

    let days = json!({"first_date": "2027-01-06", "last_date": "2027-01-08"});
    assert_eq!(titles(&client.ok("list_reminders", days)), ["Friday"]);
}

#[test]
fn a_list_hidden_in_daze_is_out_of_reach() {
    let (daze, system) = shared();
    add(
        &daze,
        &system,
        reminder("Visible", Some(due_on("2027-01-05")), None),
    );
    let hidden = SystemReminder {
        list_id: "work".to_string(),
        ..reminder("Hidden", Some(due_on("2027-01-05")), None)
    };
    add(&daze, &system, hidden);
    daze.engine
        .set_reminder_list_visible("work", false)
        .unwrap();
    let mut client = daze.client(Access::Edit);

    let answer = client.ok("list_reminders", json!({}));
    assert_eq!(titles(&answer), ["Visible"]);
    assert_eq!(answer["lists"].as_array().unwrap().len(), 1);
    let found = client.ok("search_reminders", json!({"query": "hidden"}));
    assert!(titles(&found).is_empty());

    // Returns the same error as a nonexistent reminder so hidden lists do not leak.
    let known = client.call("complete_reminder", json!({"id": "Hidden@2027-01-05"}));
    let unknown = client.call("complete_reminder", json!({"id": "Nothing@2027-01-05"}));
    assert_eq!(known.unwrap_err(), unknown.unwrap_err());
    let add = json!({"title": "New", "list_id": "work"});
    assert!(client.call("create_reminder", add).is_err());

    // Even when the hidden list is the default list for new reminders.
    daze.engine.set_default_reminder_list(Some("work")).unwrap();
    assert!(
        client
            .call("create_reminder", json!({"title": "New"}))
            .is_err()
    );
    assert!(system.take_changes().is_empty());
}

/// If the OS reassigns a list's ID, Daze treats it as a new unshared list until re-enabled.
#[test]
fn a_list_the_user_did_not_choose_is_never_shared() {
    let (bench, system) = reminder_bench();
    let daze = Daze::on(bench);
    daze.assistants
        .set_reminder_list_shared("home", true)
        .unwrap();
    add(
        &daze,
        &system,
        reminder("Milk", Some(due_on("2027-01-05")), None),
    );
    for number in 0..250 {
        add(
            &daze,
            &system,
            SystemReminder {
                list_id: "work".to_string(),
                ..reminder(&format!("Milk {number}"), Some(due_on("2027-01-04")), None)
            },
        );
    }
    let mut client = daze.client(Access::Edit);

    // Unshared lists do not appear, consume limit slots, or set `more`.
    for (tool, arguments) in [
        ("list_reminders", json!({})),
        ("search_reminders", json!({"query": "milk", "limit": 1})),
    ] {
        let answer = client.ok(tool, arguments);
        assert_eq!(titles(&answer), ["Milk"], "{tool}");
        assert_eq!(answer["more"], false, "{tool}");
        assert_eq!(answer["lists"].as_array().unwrap().len(), 1, "{tool}");
    }
    let id = json!({"id": "Milk 1@2027-01-04"});
    assert!(client.call("complete_reminder", id).is_err());

    // Simulate the shared list reappearing with a new OS identifier.
    system.lists.lock().unwrap()[1].id = "home-2".to_string();
    system.all()[0].list_id = "home-2".to_string();
    daze.engine.system_reminders_changed();
    assert!(client.call("list_reminders", json!({})).is_err());
    let id = json!({"id": "Milk@2027-01-05"});
    assert!(client.call("complete_reminder", id).is_err());
    assert!(system.take_changes().is_empty());

    let unknown = daze
        .assistants
        .set_reminder_list_shared("no such list", true);
    assert!(unknown.is_err());
}

#[test]
fn completing_a_repeating_reminder_twice_moves_it_once() {
    let (daze, system) = shared();
    add(&daze, &system, daily("Water plants"));
    let mut client = daze.client(Access::Edit);
    let id = text(&client.ok("list_reminders", json!({}))["reminders"][0]["id"]);

    let done = client.ok("complete_reminder", json!({"id": &id}));
    assert_eq!(done["completed"], "Water plants");
    assert_eq!(done["next_due"], "2027-01-06");
    let again = client.call("complete_reminder", json!({"id": &id}));
    assert!(again.unwrap_err().contains("already advanced"));
    assert_eq!(system.get("Water plants").due, Some(due_on("2027-01-06")));
}

#[test]
fn a_created_reminder_notifies_at_its_time() {
    let (daze, system) = shared();
    let mut client = daze.client(Access::Edit);
    let add = json!({"title": " Call Ana ", "due": "2027-01-07T15:30", "notes": "About May",
                     "list_id": "home"});
    let made = client.ok("create_reminder", add);
    assert_eq!(made["reminder"]["title"], "Call Ana");
    assert_eq!(made["reminder"]["due"], "2027-01-07T15:30");
    let id = text(&made["reminder"]["id"]);
    let saved = system.get(id.split('@').next().unwrap());
    assert_eq!(saved.list_id, "home");
    assert_eq!(saved.notes.as_deref(), Some("About May"));
    assert_eq!(saved.alarms.len(), 1);

    let made = client.ok(
        "create_reminder",
        json!({"title": "Taxes", "due": "2027-04-15"}),
    );
    assert_eq!(made["reminder"]["due"], "2027-04-15");
    assert_eq!(made["reminder"]["list"], "Work");
    for wrong in ["tomorrow", "2027-02-30", "09:00"] {
        let add = json!({"title": "Taxes", "due": wrong});
        assert!(client.call("create_reminder", add).is_err(), "{wrong}");
    }
}

#[test]
fn an_assistant_that_may_only_view_changes_no_reminder() {
    let (daze, system) = shared();
    add(
        &daze,
        &system,
        reminder("Milk", Some(due_on("2027-01-05")), None),
    );
    let mut client = daze.client(Access::View);
    assert!(
        client
            .call("create_reminder", json!({"title": "New"}))
            .is_err()
    );
    let id = text(&client.ok("list_reminders", json!({}))["reminders"][0]["id"]);
    assert!(client.call("complete_reminder", json!({"id": id})).is_err());
    assert!(system.take_changes().is_empty());
}

#[test]
fn without_permission_the_assistant_learns_what_the_user_can_do() {
    let (daze, system) = shared();
    *system.access.lock().unwrap() = SystemAccess::Denied;
    let refusal = daze.client(Access::View).call("list_reminders", json!({}));
    assert!(refusal.unwrap_err().contains("Settings > Reminders"));
}
