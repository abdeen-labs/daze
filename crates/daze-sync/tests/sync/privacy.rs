//! What must reach neither the server nor the log, looked for after a realistic session.

use std::sync::{Mutex, OnceLock};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use daze_core::model::{Condition, Event, EventTime};
use daze_core::platform::SecretStore;
use daze_sync::kinds::{CalendarPreferences, LocalCalendar, LocalEvent, RuleRecord};
use daze_sync::*;

use crate::common::*;
use crate::records::rule;

/// Finds something in every form it could have been written in.
struct Needle {
    name: String,
    forms: Vec<Vec<u8>>,
}

impl Needle {
    fn new(name: &str, bytes: &[u8]) -> Self {
        assert!(bytes.len() >= 7, "{name} is too short to tell from chance");
        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let mut forms = vec![bytes.to_vec(), hex.to_uppercase().into(), hex.into()];
        // As `{:?}` writes bytes.
        let list = format!("{bytes:?}");
        forms.push(list[1..list.len() - 1].into());
        // Base64 looks different depending on what comes before. Only the characters that
        // depend on nothing but these bytes are looked for.
        for before in 0..3 {
            let mut padded = vec![0; before];
            padded.extend(bytes);
            let sure = padded.len() / 3 * 4;
            for engine in [STANDARD_NO_PAD, URL_SAFE_NO_PAD] {
                let text = engine.encode(&padded);
                forms.push(text.as_bytes()[before.min(1) * 4..sure].to_vec());
            }
        }
        Self {
            name: name.into(),
            forms,
        }
    }

    fn is_in(&self, haystack: &[u8]) -> bool {
        self.forms.iter().any(|form| {
            haystack
                .windows(form.len())
                .any(|window| window == &form[..])
        })
    }
}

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

/// Everything this process logs, from all tests.
struct Log(Mutex<String>);

impl log::Log for Log {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        let line = format!("{} {}\n", record.target(), record.args());
        self.0.lock().unwrap().push_str(&line);
    }

    fn flush(&self) {}
}

fn captured() -> &'static Log {
    static LOG: OnceLock<Log> = OnceLock::new();
    let log = LOG.get_or_init(|| Log(Mutex::default()));
    if log::set_logger(log).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
    log
}

/// The keys among what a device keeps secret: its fields of 32 bytes, or of twice that for two.
fn secrets(device: &Device, whose: &str) -> Vec<Needle> {
    let mut needles = Vec::new();
    for name in [custody::ACCOUNT_SECRET, custody::ALERT_KEYS_SECRET] {
        let item = device.secrets.get(name).unwrap().unwrap();
        let mut rest = &item[1..];
        let before = needles.len();
        while let Some((len, more)) = rest.split_first_chunk() {
            let (field, more) = more.split_at(u32::from_be_bytes(*len) as usize);
            if field.len() == 32 || field.len() == 64 {
                let keys = field.chunks(32);
                needles.extend(keys.map(|key| Needle::new(&format!("{whose}: {name}"), key)));
            }
            rest = more;
        }
        assert!(needles.len() > before, "no key found in {name}");
    }
    needles
}

const CALENDAR: &str = "google:marker-account@example.test:marker-calendar";

fn marked_rule(name: &str) -> RuleRecord {
    RuleRecord {
        calendars: Some(vec![CALENDAR.into()]),
        conditions: vec![Condition::TitleContains("marker-condition".into())],
        ..rule("marker-rule-id", name)
    }
}

/// Ordinary use, accidents included, with recognizable text in everything a user writes.
/// Returns what nobody else may learn, and everything printable that came of it.
async fn session(server: &Server) -> (Vec<Needle>, String) {
    let mut said = String::new();
    let mut needles = vec![Needle::new("a marker", b"marker-")];
    let (mac, first_key) = server.mac_with_key().await;
    let mut invite = mac.client.show_invite().await.unwrap();
    let invite_code = invite.code().unwrap().to_string();
    let phone = server.device(ThisDevice::Iphone);
    let mut joining = phone
        .client
        .scan_invite(&invite_code, "marker-phone")
        .unwrap();
    phone.client.check_joining(&mut joining).await.unwrap();
    mac.client.check_invite(&mut invite).await.unwrap();
    phone.client.check_joining(&mut joining).await.unwrap();
    let token = [phone.client.device_id().unwrap().as_bytes().to_owned(); 2].concat();
    phone
        .client
        .set_push_token(&token, PushEnvironment::Production)
        .await
        .unwrap();
    let second = server.device(ThisDevice::Mac);
    let mut joining = second
        .client
        .show_joining_code("marker-second")
        .await
        .unwrap();
    let mac_code = joining.code().unwrap().to_string();
    let mut scanned = phone.client.scan_mac_code(&mac_code).unwrap();
    phone.client.approve_mac(&mut scanned).await.unwrap();
    second.client.check_joining(&mut joining).await.unwrap();
    for code in [&invite_code, &mac_code] {
        needles.push(Needle::new("a pairing code", code.as_bytes()));
        let encoded = code.rsplit(['/', ':', '=', '?']).next().unwrap();
        needles.push(Needle::new(
            "a pairing secret",
            &base32_decode(encoded)[90..122],
        ));
    }
    let again = phone.client.scan_mac_code(&mac_code);
    said += &format!("{:?} {:?}", again.is_ok(), mac.client.devices().await);

    mac.save(&marked_rule("marker-rule-name"));
    let calendar = LocalCalendar {
        id: daze_core::model::CalendarId("marker-local-id".into()),
        name: "marker-local-calendar".into(),
    };
    let time = EventTime::AllDay {
        start: "2027-03-14".parse().unwrap(),
        end: "2027-03-15".parse().unwrap(),
    };
    let mut local = Event::new(calendar.id.clone(), "marker-event-title", time);
    local.notes = Some("marker-notes".into());
    mac.save(&calendar);
    mac.save(&LocalEvent(local));
    mac.save(&CalendarPreferences {
        calendar: CALENDAR.into(),
        name: None,
        color: Some("marker-color".into()),
        visible: true,
        sort_order: 0,
        default_alerts: None,
    });
    mac.sync().await;
    phone.sync().await;
    mac.save(&marked_rule("marker-rule-mac"));
    phone.save(&marked_rule("marker-rule-phone"));
    phone.sync().await;
    said += &format!("{:?}", mac.sync().await);

    let plan = TestPlan::of(&[
        alert("marker-uid-now", "marker-title-now", NOW),
        alert("marker-uid-later", "marker-title-later", NOW + 5000),
    ]);
    said += &format!("{:?}", plan.0.lock().unwrap()[0].time);
    mac.client.publish_alerts(CALENDAR, &plan).await.unwrap();
    let push = server.send_due().await.remove(0);
    let received = opened(&phone, &push);
    said += &format!("{received:?} {:?}", read_push(&push.payload));
    phone
        .state(|state| {
            let shown = Some((received.id, received.send_at));
            phone
                .client
                .snooze(state, shown, &received.content, NOW + 600, NOW + 2400)
        })
        .unwrap();
    phone.sync().await;
    mac.client
        .register_channel(
            "00112233445566778899aabbccddeeff",
            CALENDAR,
            "marker-channel-token-0123456789abcdef",
            None,
        )
        .await
        .unwrap();

    // Something for the client to complain about.
    sqlx::query(
        "UPDATE records SET sealed = set_byte(sealed, 40, (get_byte(sealed, 40) + 1) % 256),
                change_seq = change_seq + 1000
         WHERE change_seq = (SELECT max(change_seq) FROM records)",
    )
    .execute(&server.db.pool)
    .await
    .unwrap();
    sqlx::query("UPDATE accounts SET change_seq = change_seq + 1000")
        .execute(&server.db.pool)
        .await
        .unwrap();
    phone.sync().await;

    for (device, whose) in [(&mac, "the Mac"), (&phone, "the phone")] {
        needles.extend(secrets(device, whose));
    }
    let (key, second_key) = recovery_key(&mac);
    said += &format!("{key:?} {:?}", mac.client.draft_recovery_key());
    mac.client.replace_recovery_key(&key).await.unwrap();
    for (typed, _) in [(&first_key, 0), (&second_key[..30].to_owned(), 0)] {
        let new = server.device(ThisDevice::Mac);
        let error = new.client.recover(typed, "marker-new").await.unwrap_err();
        said += &format!("{error} {error:?}");
    }
    let removal = mac
        .client
        .plan_removal(&[second.client.device_id().unwrap()])
        .await
        .unwrap();
    let keep: Vec<_> = removal.remaining.iter().map(|it| it.keys.id()).collect();
    mac.wire.cut_after(6, Fault::AnswerLost);
    let cut = mac.client.remove_devices(&removal, &keep, None).await;
    said += &format!("{cut:?}");
    mac.wire.repair();
    mac.client.resume_removal().await.unwrap();
    phone.sync().await;
    mac.save(&marked_rule("marker-rule-after"));
    mac.sync().await;
    mac.client.publish_alerts(CALENDAR, &plan).await.unwrap();
    let removed = second.client.sync(&*second.data).await.unwrap_err();
    said += &format!("{removed} {removed:?}");

    for (device, whose) in [(&mac, "the Mac"), (&phone, "the phone")] {
        needles.extend(secrets(device, whose));
    }
    // The app's database has the user's own rules, but nothing that lets anyone in.
    let key = mac.account_key();
    let id = key.id_key().record_id(RecordKind::ROSTER, "");
    let (sealed, version): (Vec<u8>, i64) =
        sqlx::query_as("SELECT sealed, version FROM records WHERE record_id = $1")
            .bind(id.as_bytes().as_slice())
            .fetch_one(&server.db.pool)
            .await
            .unwrap();
    let roster = key.record_key().open(id, version as u64, &sealed).unwrap();
    let roster = roster.body.unwrap();
    for text in [&first_key, &second_key] {
        let recipient = daze_crypto::RecoveryKey::from_text(text)
            .unwrap()
            .recipient();
        let is_login_key = |bytes: &[u8]| bytes == recipient.login_key();
        let at = roster.windows(32).position(is_login_key).unwrap();
        // The login key, the sealing key and the secret.
        for part in roster[at..at + 96].chunks(32) {
            needles.push(Needle::new("a part of the recovery recipient", part));
        }
    }
    for device in [&mac, &phone, &second] {
        let written = device.data.written.lock().unwrap();
        assert!(!written.is_empty());
        for needle in needles.iter().filter(|needle| needle.name != "a marker") {
            assert!(
                !needle.is_in(&written),
                "{} is in the app's database",
                needle.name
            );
        }
    }
    // The login key is public, and the server has it.
    needles.retain(|needle| needle.name != "a part of the recovery recipient");
    for key in [first_key, second_key] {
        needles.push(Needle::new("a recovery key", key.as_bytes()));
        let bare = key.replace('-', "");
        needles.push(Needle::new(
            "a recovery key without dashes",
            bare.as_bytes(),
        ));
    }
    (needles, said)
}

fn base32_decode(text: &str) -> Vec<u8> {
    let (mut bytes, mut buffer, mut bits) = (Vec::new(), 0u32, 0);
    for character in text.bytes() {
        let mut alphabet = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ".iter();
        let value = alphabet.position(|it| *it == character).unwrap();
        buffer = buffer << 5 | value as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    bytes
}

#[tokio::test]
async fn neither_the_server_nor_the_log_learns_anything_readable() {
    let log = captured();
    let server = Server::start().await;
    let (needles, said) = session(&server).await;
    let stolen = dump(&server.db.name);
    // That what is there would be found.
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT sealed FROM records LIMIT 1")
        .fetch_one(&server.db.pool)
        .await
        .unwrap();
    assert!(Needle::new("an encrypted record", &sealed).is_in(&stolen));
    assert!(server.count("SELECT count(*) FROM records").await > 4);
    assert!(server.count("SELECT count(*) FROM alerts").await > 0);

    let logged = log.0.lock().unwrap().clone();
    assert!(logged.contains("daze_sync"), "nothing was logged");
    for needle in &needles {
        assert!(!needle.is_in(&stolen), "{} is in the dump", needle.name);
        assert!(
            !needle.is_in(logged.as_bytes()),
            "{} is logged",
            needle.name
        );
        // Device names are for showing, and `DeviceList` is made of them.
        if needle.name != "a marker" {
            assert!(!needle.is_in(said.as_bytes()), "{} is printed", needle.name);
        }
    }
}
