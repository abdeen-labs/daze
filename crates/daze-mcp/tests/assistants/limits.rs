//! Access control, calendar hiding, and resource-limit tests.

use daze_core::engine::CalendarPatch;
use daze_core::platform::SystemCalendar;
use daze_core::recur::EditScope;
use daze_mcp::Access;
use serde_json::{Value, json};

use super::engine_support::system::{
    FakeSystem, birthdays_calendar, system_calendar, system_event,
};
use super::engine_support::{Bench, FEED_URL, TOKEN, all_day, timed};
use super::{Daze, text};

fn names(tools: &[Value]) -> Vec<String> {
    tools.iter().map(|tool| text(&tool["name"])).collect()
}

#[test]
fn a_client_that_may_view_can_change_nothing() {
    let daze = Daze::new();
    daze.add("Dentist", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    let mut viewer = daze.client(Access::View);
    let tools = viewer.tools();
    assert_eq!(
        names(&tools),
        [
            "list_calendars",
            "list_events",
            "search_events",
            "get_event",
            "find_free_time"
        ]
    );
    for tool in &tools {
        assert_eq!(tool["annotations"]["readOnlyHint"], true, "{tool}");
    }
    let id = viewer.id_on("2027-01-05", "Dentist");
    // Calling mutating tools directly by name is still rejected.
    for (tool, arguments) in [
        (
            "create_event",
            json!({"title": "New", "first_date": "2027-01-05"}),
        ),
        ("update_event", json!({"id": id, "title": "Other"})),
        ("delete_event", json!({"id": id})),
    ] {
        let refusal = viewer.call(tool, arguments).unwrap_err();
        assert!(refusal.contains("only has view access"), "{refusal}");
    }
    assert_eq!(viewer.list("2027-01-01", "2027-01-31").len(), 1);
    let detail = viewer.ok("get_event", json!({"id": id}));
    assert_eq!(detail["event"]["can_edit"], false);
    let calendars = viewer.ok("list_calendars", json!({}));
    assert_eq!(calendars["calendars"][0]["can_edit"], false);
}

#[test]
fn access_changes_apply_to_a_connected_client() {
    let daze = Daze::new();
    let (client, token) = daze.assistants.add_client("Test", Access::View).unwrap();
    let mut connected = daze.connect(&token);
    let new = json!({"title": "New", "first_date": "2027-01-05"});
    daze.assistants
        .set_access(&client.id, Access::Edit)
        .unwrap();
    connected.ok("create_event", new.clone());
    let tools = connected.tools();
    let hints = |name: &str| {
        let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
        tool["annotations"].clone()
    };
    assert_eq!(hints("create_event")["destructiveHint"], false);
    assert_eq!(hints("create_event")["idempotentHint"], false);
    assert_eq!(hints("delete_event")["destructiveHint"], true);

    daze.assistants
        .set_access(&client.id, Access::View)
        .unwrap();
    assert!(connected.call("create_event", new).is_err());
    assert_eq!(connected.tools().len(), 5);
}

#[test]
fn a_hidden_calendar_cannot_be_reached_in_any_way() {
    let daze = Daze::new();
    let private = daze.calendar_named("Private");
    let mut draft = daze.draft("Secret", timed("2027-01-05T09:00", "2027-01-05T17:00"));
    draft.calendar_id = private.clone();
    let secret = daze
        .engine
        .save_event(&draft, EditScope::AllEvents)
        .unwrap();
    daze.add("Lunch", timed("2027-01-05T12:00", "2027-01-05T13:00"));
    let mut client = daze.client(Access::Edit);
    // Capture the event ID before the calendar is hidden.
    let id = client.id_on("2027-01-05", "Secret");
    let lunch = client.id_on("2027-01-05", "Lunch");
    daze.assistants.set_calendar_hidden(&private, true).unwrap();

    let calendars = client.ok("list_calendars", json!({}));
    assert!(!calendars.to_string().contains("Private"));
    assert_eq!(client.list("2027-01-01", "2027-01-31").len(), 1);
    let found = client.ok("search_events", json!({"query": "secret"}));
    assert_eq!(found["events"], json!([]));
    // Hidden events must not leak through free-time calculations either.
    let day = json!({"first_date": "2027-01-05"});
    let free = client.ok("find_free_time", day);
    assert_eq!(free["free"][0]["end"], "2027-01-05T12:00");

    let ids = json!([private.as_str()]);
    let place = private.as_str();
    for (tool, arguments) in [
        ("get_event", json!({"id": id})),
        ("update_event", json!({"id": id, "title": "Mine"})),
        ("delete_event", json!({"id": id})),
        (
            "list_events",
            json!({"first_date": "2027-01-05", "calendar_ids": ids}),
        ),
        (
            "search_events",
            json!({"query": "secret", "calendar_ids": ids}),
        ),
        (
            "find_free_time",
            json!({"first_date": "2027-01-05", "calendar_ids": ids}),
        ),
        (
            "create_event",
            json!({"title": "In", "first_date": "2027-01-05", "calendar_id": place}),
        ),
        ("update_event", json!({"id": lunch, "calendar_id": place})),
    ] {
        let refusal = client.call(tool, arguments).unwrap_err();
        assert!(
            refusal.starts_with("No ") && refusal.contains("found"),
            "{tool}: {refusal}"
        );
        assert!(!refusal.contains("Secret") && !refusal.contains("Private"));
    }
    let kept = daze.find("2027-01-05T09:00");
    assert_eq!((kept.event_id, kept.title.as_str()), (secret, "Secret"));

    daze.assistants
        .set_calendar_hidden(&private, false)
        .unwrap();
    client.ok("get_event", json!({"id": id}));
}

#[test]
fn a_hidden_default_calendar_is_not_written_to() {
    let daze = Daze::new();
    let personal = daze.personal();
    daze.assistants
        .set_calendar_hidden(&personal, true)
        .unwrap();
    let mut client = daze.client(Access::Edit);
    let refusal = client.call(
        "create_event",
        json!({"title": "New", "first_date": "2027-01-05"}),
    );
    assert!(refusal.unwrap_err().contains("is not shared"));
    assert!(daze.show("2027-01-01", "2027-02-01").is_empty());
}

/// Calendars toggled off in Daze are omitted by default, but remain accessible by explicit ID.
#[test]
fn calendars_not_shown_in_daze_are_used_only_by_name() {
    let daze = Daze::new();
    let personal = daze.personal();
    daze.add("Lunch", timed("2027-01-05T12:00", "2027-01-05T13:00"));
    let patch = CalendarPatch {
        visible: Some(false),
        ..CalendarPatch::default()
    };
    daze.engine.update_calendar(&personal, &patch).unwrap();
    let mut client = daze.client(Access::View);
    assert!(client.list("2027-01-05", "2027-01-05").is_empty());
    let named = json!({"first_date": "2027-01-05", "calendar_ids": [personal.as_str()]});
    let named = client.ok("list_events", named);
    assert_eq!(named["events"][0]["title"], "Lunch");
}

#[test]
fn a_feed_can_be_read_without_its_address_and_not_changed() {
    let daze = Daze::new();
    daze.fetcher.feed(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\nBEGIN:VEVENT\r\nUID:a\r\n\
         DTSTAMP:20270101T000000Z\r\nDTSTART:20270105T140000Z\r\nDTEND:20270105T150000Z\r\n\
         SUMMARY:Match\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    let feed = daze.subscribe(Some("Club")).unwrap();
    let mut client = daze.client(Access::Edit);
    let calendars = client.ok("list_calendars", json!({}));
    let id = client.id_on("2027-01-05", "Match");
    let event = client.ok("get_event", json!({"id": id}));
    for shown in [&calendars, &event] {
        let shown = shown.to_string();
        assert!(!shown.contains(TOKEN) && !shown.contains(FEED_URL));
    }
    assert_eq!(event["event"]["can_edit"], false);
    let calendars = calendars["calendars"].as_array().unwrap();
    let shown = calendars.iter().find(|one| one["name"] == "Club").unwrap();
    assert_eq!(
        (&shown["source"], &shown["can_edit"]),
        (&json!("link"), &json!(false))
    );

    assert!(client.call("delete_event", json!({"id": id})).is_err());
    let new = json!({"title": "New", "first_date": "2027-01-05", "calendar_id": feed.id.as_str()});
    assert!(client.call("create_event", new).is_err());
    assert_eq!(client.list("2027-01-05", "2027-01-05").len(), 1);
}

#[test]
fn activity_says_what_was_done_but_not_to_what() {
    let daze = Daze::new();
    let mut client = daze.client(Access::Edit);
    daze.set_now("2027-01-02T12:00:00Z");
    client.ok(
        "create_event",
        json!({"title": "Surgery", "first_date": "2027-01-05"}),
    );
    client
        .call("get_event", json!({"id": "Surgery"}))
        .unwrap_err();
    let overview = daze.assistants.overview().unwrap();
    let seen: Vec<_> = overview
        .activity
        .iter()
        .map(|one| (one.tool.as_str(), one.changed, one.failed))
        .collect();
    assert_eq!(
        seen,
        [("get_event", false, true), ("create_event", true, false)]
    );
    assert!(!format!("{overview:?}").contains("Surgery"));
    let now = daze.engine.now();
    assert_eq!(overview.clients[0].last_used_at, Some(now));

    for _ in 0..60 {
        client.ok("list_calendars", json!({}));
    }
    assert_eq!(daze.assistants.overview().unwrap().activity.len(), 50);
    daze.assistants.clear_activity().unwrap();
    assert!(daze.assistants.overview().unwrap().activity.is_empty());
}

#[test]
fn a_message_that_is_too_long_ends_only_that_connection() {
    let daze = Daze::new();
    daze.add("Trip", all_day("2027-01-05", "2027-01-07"));
    let mut client = daze.client(Access::View);
    let query = "a".repeat(2 * 1024 * 1024);
    let sent = json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call",
        "params": {"name": "search_events", "arguments": {"query": query}}});
    // Write may fail mid-flight if the server closes the connection early.
    let _ = client.send(&sent);
    if let Some(answer) = client.receive() {
        assert!(answer.get("error").is_some(), "{answer}");
    }
    assert_eq!(
        daze.client(Access::View)
            .list("2027-01-05", "2027-01-05")
            .len(),
        1
    );
}

/// Helper managing fake iCloud calendars with one marker event per calendar.
struct ICloud {
    daze: Daze,
    system: std::sync::Arc<FakeSystem>,
    /// Calendar IDs that already have their marker event inserted.
    added: std::cell::RefCell<std::collections::HashSet<String>>,
}

impl ICloud {
    fn new(names: &[(&str, &str)]) -> Self {
        let bench = Bench::new();
        let system = FakeSystem::new(Vec::new());
        system.connect(&bench);
        let this = Self {
            daze: Daze::on(bench),
            system,
            added: Default::default(),
        };
        this.replace(names);
        this
    }

    /// Replaces the system calendar list with `(id, name)` pairs.
    fn replace(&self, names: &[(&str, &str)]) {
        let calendars = names.iter().map(|(id, name)| system_calendar(id, name));
        self.system.contents().calendars = Some(calendars.collect());
        let mut added = self.added.borrow_mut();
        for (id, name) in names {
            if !added.insert(id.to_string()) {
                continue;
            }
            let (start, end) = ("2027-01-05T09:00", "2027-01-05T10:00");
            let event = system_event(id, &format!("in-{id}"), name, start, end);
            self.system.add(event);
        }
        self.daze.engine.system_calendars_changed().unwrap();
    }

    fn hide(&self, name: &str, hidden: bool) {
        let mut calendars = self.daze.engine.calendars().unwrap();
        calendars.retain(|calendar| calendar.name == name);
        let id = &calendars[0].id;
        self.daze
            .assistants
            .set_calendar_hidden(id, hidden)
            .unwrap();
    }

    /// Returns the sorted names of iCloud calendars visible to assistants and verifies their events match.
    fn seen(&self) -> Vec<String> {
        let mut client = self.daze.client(Access::View);
        let listed = client.ok("list_calendars", json!({}));
        let mut listed = listed["calendars"].as_array().unwrap().clone();
        listed.retain(|calendar| calendar["source"] == "icloud");
        let mut listed = names(&listed);
        let events = client.list("2027-01-05", "2027-01-05");
        let mut titles: Vec<_> = events.iter().map(|event| text(&event["title"])).collect();
        listed.sort();
        titles.sort();
        assert_eq!(listed, titles);
        listed
    }

    fn undecided(&self) -> usize {
        let overview = self.daze.assistants.overview().unwrap();
        overview.undecided_calendars.len()
    }

    /// Advances time past the retention threshold so Daze purges missing calendars.
    fn wait(&self) {
        self.daze.engine.system_calendars_changed().unwrap();
        self.daze.pass(jiff::SignedDuration::from_hours(8 * 24));
        self.daze.engine.system_calendars_changed().unwrap();
    }
}

#[test]
fn a_hidden_icloud_calendar_stays_hidden_under_a_new_identifier() {
    let icloud = ICloud::new(&[("a", "Home"), ("b", "Private")]);
    icloud.hide("Private", true);
    assert_eq!(icloud.seen(), ["Home"]);
    icloud.replace(&[("a", "Home")]);
    icloud.wait();
    // Row was purged, so it reappears as a new calendar with a different system ID.
    icloud.replace(&[("a", "Home"), ("c", "Private"), ("d", "Garden")]);
    assert_eq!(icloud.seen(), ["Garden", "Home"]);
    assert_eq!(icloud.undecided(), 0);
    icloud.hide("Private", false);
    assert_eq!(icloud.seen(), ["Garden", "Home", "Private"]);
}

/// The system localizes the birthdays calendar title to the device language.
#[test]
fn hidden_birthdays_stay_hidden_under_another_name_and_identifier() {
    let icloud = ICloud::new(&[("a", "Home")]);
    let set = |birthdays: Option<SystemCalendar>| {
        let mut calendars = vec![system_calendar("a", "Home")];
        calendars.extend(birthdays);
        icloud.system.contents().calendars = Some(calendars);
        icloud.daze.engine.system_calendars_changed().unwrap();
    };
    let listed = || {
        let listed = icloud
            .daze
            .client(Access::View)
            .ok("list_calendars", json!({}));
        let mut listed = listed["calendars"].as_array().unwrap().clone();
        listed.retain(|calendar| calendar["source"] == "birthdays");
        names(&listed)
    };
    set(Some(birthdays_calendar("b")));
    assert_eq!(listed(), ["Birthdays"]);
    icloud.hide("Birthdays", true);
    set(None);
    icloud.wait();
    set(Some(SystemCalendar {
        title: "Geburtstage".to_string(),
        ..birthdays_calendar("c")
    }));
    assert!(listed().is_empty());
}

#[test]
fn unknown_icloud_calendars_wait_for_the_user_while_a_hidden_one_is_missing() {
    let icloud = ICloud::new(&[("a", "Home"), ("b", "Private")]);
    icloud.hide("Private", true);
    // Both renamed and re-identified, so Daze cannot tell which new calendar was Private.
    icloud.replace(&[("a", "Home"), ("c", "Diary"), ("d", "Garden")]);
    assert_eq!(icloud.seen(), ["Home"]);
    assert_eq!(icloud.undecided(), 2);
    icloud.wait();
    assert_eq!(icloud.seen(), ["Home"]);
    icloud.hide("Garden", false);
    icloud.hide("Diary", true);
    assert_eq!(icloud.seen(), ["Garden", "Home"]);
    assert_eq!(icloud.undecided(), 0);
    // Still holds after a temporary loss of all calendars (e.g., revoked OS permission).
    icloud.replace(&[]);
    assert!(icloud.seen().is_empty());
    icloud.replace(&[("a", "Home"), ("c", "Diary"), ("d", "Garden")]);
    assert_eq!(icloud.seen(), ["Garden", "Home"]);
    // Non-iCloud calendars are unaffected by missing iCloud calendars.
    let shop = icloud.daze.calendar_named("Shop");
    let listed = icloud
        .daze
        .client(Access::View)
        .ok("list_calendars", json!({}));
    assert!(listed.to_string().contains(shop.as_str()));
}

#[test]
fn a_new_icloud_calendar_is_shared_while_no_hidden_one_is_missing() {
    let icloud = ICloud::new(&[("a", "Home"), ("b", "Private")]);
    icloud.hide("Private", true);
    icloud.replace(&[("a", "Home"), ("b", "Private"), ("c", "Garden")]);
    assert_eq!(icloud.seen(), ["Garden", "Home"]);
    // Hiding tracks the calendar identity, not just its name.
    icloud.replace(&[("a", "Home"), ("b", "Diary"), ("c", "Garden")]);
    assert_eq!(icloud.seen(), ["Garden", "Home"]);
}
