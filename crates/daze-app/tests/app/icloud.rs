//! iCloud events are read from the system, which syncs them when it likes.

use std::sync::Arc;
use std::time::Duration;

use daze_core::engine::ChangeSet;
use daze_core::model::*;
use daze_core::platform::SystemCalendar;
use daze_core::provider::LinkSubscription;
use daze_core::recur::EditScope;
use daze_sync::kinds::AppPreferences;
use daze_sync::{ThisDevice, records};

use crate::common::*;
use crate::engine_support::system::*;
use crate::engine_support::*;
use crate::records::Raw;

/// A device on which the system calls the calendars "Home" and "Work" something of its own.
fn device(server: &Server, kind: ThisDevice, prefix: &str) -> (Device, Arc<FakeSystem>) {
    let bench = Bench::new();
    let system = FakeSystem::new(vec![
        system_calendar(&format!("{prefix}-home"), "Home"),
        system_calendar(&format!("{prefix}-work"), "Work"),
    ]);
    system.connect(&bench);
    (server.device(kind, bench), system)
}

fn colored(prefix: &str, name: &str, title: &str, color: &str) -> SystemCalendar {
    SystemCalendar {
        color: color.into(),
        ..system_calendar(&format!("{prefix}-{name}"), title)
    }
}

fn id_of(device: &Device, title: &str, color: &str) -> CalendarId {
    let calendars = device.engine.calendars().unwrap();
    let mut found = calendars
        .into_iter()
        .filter(|one| one.name == title && one.color == color);
    found.next().unwrap().id
}

fn alerts(minutes: u32) -> Option<AlertDefaults> {
    Some(AlertDefaults {
        timed: vec![before(minutes)],
        all_day: vec![],
    })
}

fn set_color(device: &Device, system: &FakeSystem, id: &str, color: &str) {
    for calendar in system.contents().calendars.iter_mut().flatten() {
        if calendar.id == id {
            calendar.color = color.into();
        }
    }
    device.engine.system_calendars_changed().unwrap();
}

/// A Mac and a phone with two calendars called "Work" each, in these colors.
async fn with_two_named_work(server: &Server, colors: [&str; 2]) -> [(Device, Arc<FakeSystem>); 2] {
    let make = |kind, prefix| {
        let bench = Bench::new();
        let system = FakeSystem::new(vec![
            colored(prefix, "one", "Work", colors[0]),
            colored(prefix, "two", "Work", colors[1]),
        ]);
        system.connect(&bench);
        (server.device(kind, bench), system)
    };
    let mac = make(ThisDevice::Mac, "a");
    mac.0.create_account(server).await;
    let phone = make(ThisDevice::Iphone, "b");
    phone.0.join(&mac.0).await;
    [mac, phone]
}

#[tokio::test(flavor = "multi_thread")]
async fn calendars_with_the_same_title_keep_settings_of_their_own() {
    let server = Server::start().await;
    let [(mac, on_mac), (phone, on_phone)] =
        with_two_named_work(&server, ["#112233", "#445566"]).await;
    for (color, minutes) in [("#112233", 5), ("#445566", 30)] {
        let id = id_of(&mac, "Work", color);
        let set = mac.engine.set_calendar_default_alerts(&id, alerts(minutes));
        set.unwrap();
    }
    let rule = AlertRule {
        id: RuleId(String::new()),
        name: "Early".into(),
        enabled: true,
        priority: 0,
        calendars: Some(vec![id_of(&mac, "Work", "#445566")]),
        conditions: vec![],
        action: RuleAction::Replace,
        alerts: vec![before(60)],
    };
    mac.engine.save_alert_rule(rule).unwrap();
    mac.sync().await;
    phone.sync().await;
    let rules = phone.engine.alert_settings().unwrap().rules;
    let second = id_of(&phone, "Work", "#445566");
    assert_eq!(rules[0].calendars, Some(vec![second]));
    let on_the_phone = |color: &str| {
        let id = id_of(&phone, "Work", color);
        phone.calendar(&id).default_alerts
    };
    assert_eq!(on_the_phone("#112233"), alerts(5));
    assert_eq!(on_the_phone("#445566"), alerts(30));

    // The new color reaches one device before the other, and the settings stay with the calendar.
    set_color(&mac, &on_mac, "a-one", "#778899");
    mac.sync().await;
    phone.sync().await;
    set_color(&phone, &on_phone, "b-one", "#778899");
    phone.sync().await;
    let id = id_of(&phone, "Work", "#778899");
    assert_eq!(phone.calendar(&id).default_alerts, alerts(5));
    let changed = phone.engine.set_calendar_default_alerts(&id, alerts(10));
    changed.unwrap();
    phone.sync().await;
    mac.sync().await;
    let on_the_mac = |color: &str| mac.calendar(&id_of(&mac, "Work", color)).default_alerts;
    assert_eq!(on_the_mac("#778899"), alerts(10));
    assert_eq!(on_the_mac("#445566"), alerts(30));
}

/// Only the Mac sees a second calendar with the title, such as one that was just shared.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_calendar_with_the_title_takes_nothing_from_the_first() {
    let server = Server::start().await;
    let (mac, on_mac) = device(&server, ThisDevice::Mac, "a");
    mac.create_account(&server).await;
    let (phone, _on_phone) = device(&server, ThisDevice::Iphone, "b");
    phone.join(&mac).await;
    let own = id_of(&mac, "Work", "#336699");
    mac.engine
        .set_calendar_default_alerts(&own, alerts(5))
        .unwrap();
    mac.sync().await;
    phone.sync().await;

    let shared = colored("a", "shared", "Work", "#FF0000");
    let mut calendars = on_mac.contents().calendars.clone().unwrap();
    calendars.insert(0, shared);
    on_mac.contents().calendars = Some(calendars);
    mac.engine.system_calendars_changed().unwrap();
    for device in [&mac, &phone, &mac, &phone] {
        device.sync().await;
    }
    let shared = id_of(&mac, "Work", "#FF0000");
    assert_eq!(mac.calendar(&shared).default_alerts, None);
    // The phone, which sees only one, still means the right one.
    let there = id_of(&phone, "Work", "#336699");
    assert_eq!(phone.calendar(&there).default_alerts, alerts(5));
    phone
        .engine
        .set_calendar_default_alerts(&there, alerts(15))
        .unwrap();
    phone.sync().await;
    mac.sync().await;
    assert_eq!(mac.calendar(&own).default_alerts, alerts(15));
    assert_eq!(mac.calendar(&shared).default_alerts, None);
}

/// The new device sees two from the start, and the old one only ever saw the first.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_device_with_a_second_calendar_learns_which_one_the_settings_are_for() {
    let server = Server::start().await;
    let (phone, _on_phone) = device(&server, ThisDevice::Iphone, "b");
    phone.create_account(&server).await;
    let own = id_of(&phone, "Work", "#336699");
    let set = phone.engine.set_calendar_default_alerts(&own, alerts(5));
    set.unwrap();
    phone.sync().await;
    let bench = Bench::new();
    let on_mac = FakeSystem::new(vec![
        colored("a", "shared", "Work", "#FF0000"),
        colored("a", "own", "Work", "#336699"),
    ]);
    on_mac.connect(&bench);
    let mac = server.device(ThisDevice::Mac, bench);
    mac.join(&phone).await;
    for device in [&phone, &phone, &mac] {
        device.sync().await;
    }
    assert_eq!(phone.calendar(&own).default_alerts, alerts(5));
    let on_the_mac = |color: &str| mac.calendar(&id_of(&mac, "Work", color)).default_alerts;
    assert_eq!(on_the_mac("#336699"), alerts(5));
    assert_eq!(on_the_mac("#FF0000"), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_of_calendars_that_look_the_same_stay_on_the_device() {
    let server = Server::start().await;
    let [(mac, on_mac), (phone, on_phone)] =
        with_two_named_work(&server, ["#112233", "#112233"]).await;
    let id = id_of(&mac, "Work", "#112233");
    mac.engine
        .set_calendar_default_alerts(&id, alerts(5))
        .unwrap();
    mac.engine.set_default_calendar(Some(&id)).unwrap();
    mac.sync().await;
    phone.sync().await;
    assert_eq!(mac.calendar(&id).default_alerts, alerts(5));
    let there = phone.engine.app_settings().unwrap();
    assert!(!there.default_calendar_is_chosen);
    let calendars = phone.engine.calendars().unwrap();
    assert!(calendars.iter().all(|one| one.default_alerts.is_none()));

    // Another color settles which one it is. The Mac's settings are for the calendar "a-one" or
    // "a-two", so both devices recolor the one that has none.
    let is_first = mac.calendar(&id).remote_id.as_deref() == Some("a-one");
    let other = if is_first { "two" } else { "one" };
    set_color(&mac, &on_mac, &format!("a-{other}"), "#445566");
    set_color(&phone, &on_phone, &format!("b-{other}"), "#445566");
    for device in [&phone, &mac, &phone] {
        device.sync().await;
    }
    let there = id_of(&phone, "Work", "#112233");
    assert_eq!(phone.calendar(&there).default_alerts, alerts(5));
    // Where new events go never follows a color. On the Mac it is the calendar that they chose.
    assert_eq!(chosen(&phone), None);
    assert_eq!(chosen(&mac), Some(id));
}

/// Where new events go, if that was chosen.
fn chosen(device: &Device) -> Option<CalendarId> {
    let settings = device.engine.app_settings().unwrap();
    let is_chosen = settings.default_calendar_is_chosen;
    settings.default_calendar.filter(|_| is_chosen)
}

fn set_calendars(device: &Device, system: &FakeSystem, calendars: &[SystemCalendar]) {
    system.contents().calendars = Some(calendars.to_vec());
    device.engine.system_calendars_changed().unwrap();
}

/// What the account says about where new events go, as this device last heard it.
fn chosen_for_all(device: &Device) -> Option<String> {
    let read = device.engine.transaction(|tx| {
        let record = records::get::<AppPreferences>(&Raw(tx), AppPreferences::KEY)?;
        Ok::<_, daze_sync::Error>((record, ChangeSet::default()))
    });
    read.unwrap().unwrap().default_calendar
}

#[tokio::test(flavor = "multi_thread")]
async fn an_icloud_calendar_chosen_for_new_events_is_chosen_for_that_device_alone() {
    let server = Server::start().await;
    let (mac, _on_mac) = device(&server, ThisDevice::Mac, "a");
    mac.create_account(&server).await;
    let (phone, on_phone) = device(&server, ThisDevice::Iphone, "b");
    phone.join(&mac).await;
    let make = |name| {
        mac.engine
            .create_local_calendar(name, "#AA3355")
            .unwrap()
            .id
    };
    let (family, club) = (make("Family"), make("Club"));
    mac.engine.set_default_calendar(Some(&family)).unwrap();
    mac.sync().await;
    phone.sync().await;
    assert_eq!(chosen(&phone), Some(family.clone()));

    let work = id_of(&phone, "Work", "#336699");
    phone.engine.set_default_calendar(Some(&work)).unwrap();
    phone.sync().await;
    mac.sync().await;
    assert_eq!(chosen_for_all(&mac), Some(family.0.clone()));
    assert_eq!(chosen(&mac), Some(family));

    // What is chosen elsewhere later doesn't change it, but is there when the calendar is gone.
    mac.engine.set_default_calendar(Some(&club)).unwrap();
    mac.sync().await;
    phone.sync().await;
    assert_eq!(chosen(&phone), Some(work.clone()));
    let home = system_calendar("b-home", "Home");
    set_calendars(&phone, &on_phone, std::slice::from_ref(&home));
    phone.sync().await;
    assert_eq!(chosen(&phone), Some(club.clone()));
    let theirs = system_calendar("b-theirs", "Work");
    set_calendars(&phone, &on_phone, &[home.clone(), theirs]);
    phone.sync().await;
    assert_eq!(chosen(&phone), Some(club.clone()));
    mac.sync().await;
    assert_eq!(chosen_for_all(&mac), Some(club.0));
}

/// Someone else can give a calendar any title and color, whenever they like, and share it with the
/// user.
#[tokio::test(flavor = "multi_thread")]
async fn a_calendar_that_looks_like_the_chosen_one_never_becomes_the_default() {
    let server = Server::start().await;
    let (mac, on_mac) = device(&server, ThisDevice::Mac, "a");
    mac.create_account(&server).await;
    let work = id_of(&mac, "Work", "#336699");
    mac.engine.set_default_calendar(Some(&work)).unwrap();
    mac.sync().await;
    // One was there before the phone joined.
    let (phone, on_phone) = device(&server, ThisDevice::Iphone, "b");
    phone.join(&mac).await;

    let steps: [&[(&str, &str, &str)]; 6] = [
        &[("work", "Work", "#336699"), ("theirs", "Other", "#336699")],
        // Renamed, then recolored.
        &[("work", "Work", "#336699"), ("theirs", "Work", "#336699")],
        &[("work", "Work", "#336699"), ("theirs", "Work", "#445566")],
        &[("theirs", "Work", "#445566")],
        &[("theirs", "Work", "#336699")],
        &[("late", "Work", "#336699")],
    ];
    for (at, step) in steps.into_iter().enumerate() {
        for (device, system, prefix) in [(&mac, &on_mac, "a"), (&phone, &on_phone, "b")] {
            let calendars: Vec<_> = step
                .iter()
                .map(|(name, title, color)| colored(prefix, name, title, color))
                .collect();
            set_calendars(device, system, &calendars);
        }
        // Any change to the record has the others look at it again.
        mac.engine
            .set_default_event_minutes(20 + at as u32)
            .unwrap();
        for device in [&mac, &phone, &mac] {
            device.sync().await;
        }
        assert_eq!(chosen(&phone), None, "step {at}");
        let still_there = at < 3;
        assert_eq!(chosen(&mac), still_there.then(|| work.clone()), "step {at}");
        assert_eq!(chosen_for_all(&phone), None, "step {at}");
    }
}

/// The phone had a default calendar of its own, which gives way to the account's.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_joins_without_the_default_calendar_leaves_the_choice_alone() {
    let server = Server::start().await;
    let (mac, _on_mac) = device(&server, ThisDevice::Mac, "a");
    mac.create_account(&server).await;
    // As a Google calendar is on a device that isn't signed in to that account.
    let elsewhere = AppPreferences {
        default_calendar: Some("not-on-the-phone".into()),
        default_event_minutes: None,
    };
    let done: daze_sync::Result<()> = mac.engine.transaction(|tx| {
        records::put(&Raw(tx), &elsewhere)?;
        Ok(((), ChangeSet::default()))
    });
    done.unwrap();
    mac.sync().await;
    let (phone, _on_phone) = device(&server, ThisDevice::Iphone, "b");
    let own = phone
        .engine
        .create_local_calendar("Own", "#AA3355")
        .unwrap();
    phone.engine.set_default_calendar(Some(&own.id)).unwrap();
    phone.join(&mac).await;
    phone.sync().await;
    mac.sync().await;
    assert_eq!(chosen(&phone), None);
    assert_eq!(chosen_for_all(&mac), elsewhere.default_calendar);
}

/// The same event on a device, whose own ID for it is different.
fn arrives(system: &FakeSystem, prefix: &str, uid: &str, title: &str, day: &str) {
    let calendar = format!("{prefix}-work");
    let mut event = system_event(
        &calendar,
        &format!("{prefix}-{uid}"),
        title,
        &format!("{day}T10:00"),
        &format!("{day}T11:00"),
    );
    event.external_id = Some(uid.into());
    system.add(event);
}

#[tokio::test(flavor = "multi_thread")]
async fn alerts_set_in_daze_follow_an_icloud_event_to_the_other_device() {
    let server = Server::start().await;
    let (mac, on_mac) = device(&server, ThisDevice::Mac, "a");
    mac.create_account(&server).await;
    let (phone, on_phone) = device(&server, ThisDevice::Iphone, "b");
    phone.join(&mac).await;
    for (system, prefix) in [(&on_mac, "a"), (&on_phone, "b")] {
        arrives(system, prefix, "shared", "Review", "2027-01-05");
    }
    let there = mac.find("2027-01-05T10:00");
    let mut draft = mac
        .engine
        .draft_for_editing(&there.event_id, &there.key)
        .unwrap();
    draft.alerts = Some(vec![before(45)]);
    mac.engine.save_event(&draft, EditScope::AllEvents).unwrap();
    mac.engine
        .save_alert_rule(AlertRule {
            id: RuleId(String::new()),
            name: "Work, too".into(),
            enabled: true,
            priority: 0,
            calendars: Some(vec![there.calendar_id]),
            conditions: vec![],
            action: RuleAction::Replace,
            alerts: vec![before(5)],
        })
        .unwrap();
    mac.sync().await;
    phone.sync().await;
    assert_eq!(
        phone.due("2027-01-06T00:00:00Z")[0].fire_at,
        at("2027-01-05T14:15:00Z")
    );
    assert_eq!(server.schedule().await, [at("2027-01-05T14:15:00Z")]);

    // The rule names the calendar with the same title, whatever the system calls it here.
    arrives(&on_phone, "b", "other", "Standup", "2027-01-06");
    let due = phone.due("2027-01-07T00:00:00Z");
    assert_eq!(due[1].fire_at, at("2027-01-06T14:55:00Z"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_does_not_have_the_event_yet_leaves_its_alert_alone() {
    let server = Server::start().await;
    let (mac, on_mac) = device(&server, ThisDevice::Mac, "a");
    mac.create_account(&server).await;
    let (phone, on_phone) = device(&server, ThisDevice::Iphone, "b");
    phone.join(&mac).await;
    arrives(&on_mac, "a", "first", "First", "2027-01-05");
    arrives(&on_phone, "b", "second", "Second", "2027-01-06");
    for device in [&mac, &phone, &mac, &phone] {
        device.sync().await;
    }
    let both = [at("2027-01-05T14:50:00Z"), at("2027-01-06T14:50:00Z")];
    assert_eq!(server.schedule().await, both);

    // Whoever published an alert takes it away when the event is gone.
    on_mac.delete("first");
    mac.engine.system_calendars_changed().unwrap();
    mac.sync().await;
    phone.sync().await;
    assert_eq!(server.schedule().await, both[1..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renamed_icloud_calendar_stays_in_the_rules() {
    let server = Server::start().await;
    let (mac, on_mac) = device(&server, ThisDevice::Mac, "a");
    mac.create_account(&server).await;
    let (phone, on_phone) = device(&server, ThisDevice::Iphone, "b");
    phone.join(&mac).await;
    let work = |device: &Device, name: &str| {
        let calendars = device.engine.calendars().unwrap();
        calendars
            .into_iter()
            .find(|one| one.name == name)
            .unwrap()
            .id
    };
    mac.engine
        .save_alert_rule(AlertRule {
            id: RuleId(String::new()),
            name: "Work".into(),
            enabled: true,
            priority: 0,
            calendars: Some(vec![work(&mac, "Work")]),
            conditions: vec![],
            action: RuleAction::Replace,
            alerts: vec![before(5)],
        })
        .unwrap();
    mac.sync().await;
    phone.sync().await;
    // The title reaches one device before the other.
    for (device, system, id) in [(&mac, &on_mac, "a-work"), (&phone, &on_phone, "b-work")] {
        for calendar in system.contents().calendars.iter_mut().flatten() {
            if calendar.id == id {
                calendar.title = "Job".into();
            }
        }
        device.engine.system_calendars_changed().unwrap();
        mac.sync().await;
        phone.sync().await;
    }
    for device in [&mac, &phone] {
        let rule = device.engine.alert_settings().unwrap().rules.remove(0);
        assert_eq!(rule.calendars, Some(vec![work(device, "Job")]));
    }
}

fn feed_with(title: &str, start: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:a\r\n\
         DTSTART;TZID=America/New_York:{start}\r\nDURATION:PT1H\r\nSUMMARY:{title}\r\n\
         END:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

/// The phone follows a feed with one event, and its alert is on the server.
async fn follow_a_feed(phone: &Device) {
    // For subscribing, and again before publishing.
    for _ in 0..2 {
        phone.fetcher.feed(&feed_with("Glaze", "20270106T090000"));
    }
    let request = LinkSubscription::new(FEED_URL, None, "#123456").unwrap();
    phone.engine.subscribe(request).await.unwrap();
    phone.sync().await;
}

/// iOS suspends the phone's app right after a background refresh, so whatever hasn't reached the
/// server by then may stay there for hours.
#[tokio::test(flavor = "multi_thread")]
async fn a_background_refresh_ends_once_the_new_alerts_are_on_the_server() {
    let server = Server::start().await;
    let mac = server.mac_with_account().await;
    let (phone, system) = device(&server, ThisDevice::Iphone, "b");
    phone.join(&mac).await;
    follow_a_feed(&phone).await;
    assert_eq!(server.schedule().await, [at("2027-01-06T13:50:00Z")]);

    // Both sources changed while the app was suspended, and no one told it. The feed's refresh is
    // slower than a round, and another one that is under way when the background refresh starts.
    phone.wait_until("2027-01-01T14:00:00Z");
    system.add(system_event(
        "b-home",
        "dentist",
        "Dentist",
        "2027-01-05T10:00",
        "2027-01-05T11:00",
    ));
    *phone.fetcher.delay.lock().unwrap() = Duration::from_millis(500);
    for _ in 0..3 {
        phone.fetcher.feed(&feed_with("Glaze", "20270107T090000"));
    }
    let engine = phone.engine.clone();
    let under_way = tokio::spawn(async move { engine.refresh_due_calendars().await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    phone.app.refresh_everything().await.unwrap();
    assert_eq!(
        server.schedule().await,
        [at("2027-01-05T14:50:00Z"), at("2027-01-07T13:50:00Z")]
    );
    under_way.await.unwrap().unwrap();
}

/// A calendar source that can't be reached mustn't use up the time that iOS gives.
#[tokio::test(flavor = "multi_thread")]
async fn icloud_alerts_are_published_while_a_slow_feed_is_still_being_fetched() {
    let server = Server::start().await;
    let mac = server.mac_with_account().await;
    let (phone, system) = device(&server, ThisDevice::Iphone, "b");
    phone.join(&mac).await;
    follow_a_feed(&phone).await;
    phone.wait_until("2027-01-01T14:00:00Z");
    system.add(system_event(
        "b-home",
        "dentist",
        "Dentist",
        "2027-01-05T10:00",
        "2027-01-05T11:00",
    ));
    *phone.fetcher.delay.lock().unwrap() = Duration::from_secs(3600);
    let refresh = phone.app.refresh_everything();
    let given_up = tokio::time::timeout(Duration::from_secs(5), refresh).await;
    assert!(given_up.is_err());
    assert!(
        server
            .schedule()
            .await
            .contains(&at("2027-01-05T14:50:00Z"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_background_refresh_that_fails_publishes_the_next_time() {
    let server = Server::start().await;
    let mac = server.mac_with_account().await;
    let (phone, system) = device(&server, ThisDevice::Iphone, "b");
    // Without an account there is nothing to publish, and that isn't a failure.
    phone.app.refresh_everything().await.unwrap();
    phone.join(&mac).await;
    system.add(system_event(
        "b-home",
        "dentist",
        "Dentist",
        "2027-01-05T10:00",
        "2027-01-05T11:00",
    ));
    phone.go_offline(true);
    phone.app.refresh_everything().await.unwrap_err();
    assert!(server.schedule().await.is_empty());
    phone.go_offline(false);
    phone.app.refresh_everything().await.unwrap();
    assert_eq!(server.schedule().await, [at("2027-01-05T14:50:00Z")]);
}

/// Each device makes the events itself from its contacts, with identifiers of its own, and names
/// the calendar in its language.
#[tokio::test(flavor = "multi_thread")]
async fn a_birthday_on_two_devices_alerts_once_with_the_settings_of_either() {
    let server = Server::start().await;
    let make = |kind, id: &str, name: &str| {
        let bench = Bench::new();
        let system = FakeSystem::new(vec![SystemCalendar {
            title: name.into(),
            ..birthdays_calendar(id)
        }]);
        system.connect(&bench);
        system.add(birthday(id, id, "Kate Bell’s 49th Birthday", "2027-01-05"));
        (server.device(kind, bench), id_of_birthdays(name))
    };
    let (mac, on_mac) = make(ThisDevice::Mac, "a", "Birthdays");
    mac.create_account(&server).await;
    let (phone, on_phone) = make(ThisDevice::Iphone, "b", "Geburtstage");
    phone.join(&mac).await;
    let day_before = Some(AlertDefaults {
        timed: vec![],
        all_day: vec![on_day(1, 9 * 60)],
    });
    let id = on_mac(&mac);
    mac.engine
        .set_calendar_default_alerts(&id, day_before.clone())
        .unwrap();
    for device in [&mac, &phone, &mac, &phone] {
        device.sync().await;
    }
    assert_eq!(phone.calendar(&on_phone(&phone)).default_alerts, day_before);
    assert_eq!(server.schedule().await, [at("2027-01-04T14:00:00Z")]);

    // The phone finds its own event for the alert that the Mac may have published.
    let alert = phone.due("2027-01-05T00:00:00Z").remove(0);
    let opened = phone.engine.event_detail(&alert.event_id, &alert.key);
    assert_eq!(opened.unwrap().event.title, "Kate Bell’s 49th Birthday");
}

fn id_of_birthdays(name: &str) -> impl Fn(&Device) -> CalendarId + use<> {
    let name = name.to_string();
    move |device| id_of(device, &name, "#336699")
}
