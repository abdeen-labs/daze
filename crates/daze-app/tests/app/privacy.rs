//! The check that ends milestone 4: after a realistic session with whole devices, nothing the
//! user wrote is in the server's database. `daze-sync` has the same for keys and for its log.

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use daze_core::model::*;

use crate::common::*;
use crate::engine_support::*;

/// The whole database as `pg_dump` writes it, followed by everything binary in it as it is.
fn dump(database: &str) -> Vec<u8> {
    let container =
        std::env::var("DAZE_PG_CONTAINER").unwrap_or_else(|_| "daze-test-postgres".into());
    let output = std::process::Command::new("docker")
        .args(["exec", &container, "pg_dump", "-U", "daze", database])
        .output()
        .expect("docker, to run pg_dump in the database's container");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");
    let mut dump = output.stdout;
    let text = String::from_utf8(dump.clone()).unwrap();
    for part in text.split("\\x").skip(1) {
        let digits: Vec<u8> = part
            .bytes()
            .map_while(|byte| (byte as char).to_digit(16).map(|digit| digit as u8))
            .collect();
        dump.push(b'\n');
        dump.extend(digits.as_chunks::<2>().0.iter().map(|[a, b]| a << 4 | b));
    }
    dump
}

/// Whether the text is there as it is, or in Base64 at any offset.
fn is_in(dump: &[u8], text: &str) -> bool {
    let mut forms = vec![text.as_bytes().to_vec()];
    for before in 0..3 {
        let mut padded = vec![0; before];
        padded.extend(text.as_bytes());
        let sure = padded.len() / 3 * 4;
        for engine in [STANDARD_NO_PAD, URL_SAFE_NO_PAD] {
            let encoded = engine.encode(&padded);
            forms.push(encoded.as_bytes()[before.min(1) * 4..sure].to_vec());
        }
    }
    forms
        .iter()
        .any(|form| dump.windows(form.len()).any(|window| window == &form[..]))
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_the_user_wrote_is_in_the_servers_database() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let calendar = mac
        .engine
        .create_local_calendar("marker-calendar", "#AA3355")
        .unwrap();
    let mut draft = mac.draft(
        "marker-title",
        timed("2027-01-05T10:00", "2027-01-05T11:00"),
    );
    draft.calendar_id = calendar.id.clone();
    draft.location = Some("marker-location".into());
    draft.notes = Some("marker-notes".into());
    let event = mac
        .engine
        .save_event(&draft, daze_core::recur::EditScope::AllEvents)
        .unwrap();
    let rule = mac
        .engine
        .save_alert_rule(AlertRule {
            id: RuleId(String::new()),
            name: "marker-rule".into(),
            enabled: true,
            priority: 0,
            calendars: Some(vec![calendar.id.clone()]),
            conditions: vec![Condition::TitleContains("marker-t".into())],
            action: RuleAction::Replace,
            alerts: vec![before(25)],
        })
        .unwrap();
    mac.sync().await;
    phone.sync().await;
    for device in [&mac, &phone] {
        device.wait_until("2027-01-05T14:35:00Z");
    }
    assert_eq!(server.alerts_due().await.len(), 1);
    let shown = phone.due("2027-01-05T14:40:00Z").remove(0);
    phone
        .app
        .snooze_alert(
            &shown.id,
            &shown.event_id,
            &shown.key,
            at("2027-01-05T14:55:00Z"),
        )
        .unwrap();
    phone.sync().await;
    mac.sync().await;
    assert_eq!(server.schedule().await.len(), 2);

    let dump = dump(&server.db.name);
    // It would be found if it were there.
    assert!(is_in(&dump, HOST) || is_in(&dump, "device_id"));
    for marker in [
        "marker-calendar",
        "marker-title",
        "marker-location",
        "marker-notes",
        "marker-rule",
        "marker-t",
        calendar.id.as_str(),
        event.as_str(),
        rule.as_str(),
        "America/New_York",
        "Second Mac",
    ] {
        assert!(!is_in(&dump, marker), "{marker} is on the server");
    }
}
