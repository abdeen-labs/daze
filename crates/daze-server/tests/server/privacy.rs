//! What must never be in the database or the log, looked for in both after a realistic session.

use std::io::Write;
use std::sync::{Arc, Mutex};

use axum::extract::ConnectInfo;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use daze_proto::*;
use daze_server::logging;
use daze_server::push::{PushError, Reason};
use tracing_subscriber::fmt::MakeWriter;

use crate::common::*;

/// Finds something in every form it could have been written in.
struct Needle {
    name: String,
    forms: Vec<Vec<u8>>,
}

impl Needle {
    fn new(name: &str, bytes: &[u8]) -> Self {
        assert!(bytes.len() >= 7, "{name} is too short to tell from chance");
        let mut forms = vec![bytes.to_vec()];
        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        forms.push(hex.to_uppercase().into_bytes());
        forms.push(hex.into_bytes());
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

#[track_caller]
fn assert_none(needles: &[Needle], haystack: &[u8], place: &str) {
    for needle in needles {
        assert!(!needle.is_in(haystack), "{} is in {place}", needle.name);
    }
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

const GOOGLE_CALENDAR: &str = "marker-google-calendar@example.test";
const CHANNEL_TOKEN: &str = "marker-channel-token-0123456789abcdef";

/// Two accounts' worth of ordinary use, with recognizable text in everything a user writes.
/// Returns what the server must not keep.
async fn session(server: &Server) -> Vec<Needle> {
    let mut account = server.account().await;
    let mac = account.mac.clone();
    let phone = account.add_phone(server).await;
    phone.register_push(&token(&phone)).await;
    let second = account.add_mac(server, &phone).await;
    second.register_push(&token(&second)).await;
    let roster = account
        .roster
        .with_name(&mac.keys, "marker-device-name", server.now())
        .unwrap();
    let write = account.put_records(vec![seal_roster(
        &account.key,
        &roster,
        account.roster_version,
    )]);
    let _: PutRecordsResponse = mac.post("/v1/records", &write).await.ok();
    account.roster = roster;
    account.roster_version += 1;

    account
        .write(&rule("marker-rule-name", "marker-rule-body"), 0)
        .await;
    account
        .write(&rule("marker-rule-name", "marker-rule-body-two"), 1)
        .await;
    let now = server.now();
    let sent = account
        .publish_one("marker-title-sent", now, now + 900)
        .await;
    account
        .publish_one("marker-title-later", now + 5000, now + 9000)
        .await;
    server.pusher.answer_next(Err(PushError::Temporary {
        reason: Reason::new("Busy"),
        retry_after: None,
    }));
    server.send_due().await;
    account
        .publish_one("marker-title-retried", now, now + 900)
        .await;
    server.pusher.answer_next(Err(PushError::BadToken));
    server.send_due().await;
    phone.register_push(&token(&phone)).await;
    phone.dismiss(sent, now).await.done();

    let channel = ChannelId([0xC4; 16]);
    let request = PutChannelRequest {
        calendar_id: account.calendar(GOOGLE_CALENDAR),
        token: Sensitive(CHANNEL_TOKEN.into()),
        expires_at: now + 100_000,
    };
    mac.put(&format!("/v1/channels/{channel}"), &request)
        .await
        .done();
    for token in [CHANNEL_TOKEN, "marker-wrong-token"] {
        google_notice(server, channel, token).await;
    }
    server.send_due().await;

    let old_recovery = account.recovery.to_text().to_string();
    account.replace_recovery(server, &mac).await.done();
    let recovered = server.device(Platform::Macos);
    let _: RecoveryLoginResponse = recovered
        .send_raw(recovery_login(&recovered, &account.recovery))
        .await
        .ok();
    account.remove(&mac, &recovered).await;
    account.remove(&mac, &second).await;
    let pin = account.roster.head();
    let old_key = account.key.clone();
    let rotating = account
        .prepare_rotation(server, &mac, &[&second], &pin)
        .await;
    account.commit_rotation(&mac, rotating).await;
    account
        .publish_one("marker-title-new-key", server.now(), server.now() + 900)
        .await;
    server.send_due().await;

    let mut needles = vec![
        Needle::new("a marker", b"marker-"),
        Needle::new("the calendar's ID", GOOGLE_CALENDAR.as_bytes()),
        Needle::new("the channel's token", CHANNEL_TOKEN.as_bytes()),
        Needle::new("the recovery key", old_recovery.as_bytes()),
        Needle::new(
            "the new recovery key",
            account.recovery.to_text().as_bytes(),
        ),
        Needle::new(
            "the recovery key without its dashes",
            old_recovery.replace('-', "").as_bytes(),
        ),
    ];
    for (name, key) in [("old", &old_key), ("new", &account.key)] {
        for (part, bytes) in [
            ("account key", &key.expose_bytes()[..]),
            ("alert key", &key.alert_key().expose_bytes()[..]),
            ("ID key", &key.id_key().expose_bytes()[..]),
        ] {
            needles.push(Needle::new(&format!("the {name} {part}"), bytes));
        }
    }
    for device in [&mac, &phone, &second, &recovered] {
        let private = device.keys.expose_bytes();
        needles.push(Needle::new("a signing key", &private[..32]));
        needles.push(Needle::new("a sealing key", &private[32..]));
    }
    assert_eq!(account.codes.len(), 2);
    for code in &account.codes {
        needles.push(Needle::new("a pairing code", code.as_bytes()));
        let encoded = code.rsplit(['/', ':', '=', '?']).next().unwrap();
        let bytes = base32_decode(encoded);
        // Version, flow, session, time and public keys come first.
        let keys = [&mac, &second, &phone].map(|device| *device.keys.public().signing());
        assert!(keys.iter().any(|key| bytes[26..58] == key[..]));
        needles.push(Needle::new("a pairing secret", &bytes[90..122]));
    }
    needles
}

async fn google_notice(server: &Server, channel: ChannelId, token: &str) {
    let uri = format!(
        "https://www.googleapis.com/calendar/v3/calendars/{GOOGLE_CALENDAR}/events?alt=json"
    );
    server
        .google(&[
            ("X-Goog-Channel-ID", &channel.to_string()),
            ("X-Goog-Channel-Token", token),
            ("X-Goog-Resource-State", "exists"),
            ("X-Goog-Resource-ID", "marker-resource-id"),
            ("X-Goog-Resource-URI", &uri),
            ("X-Goog-Message-Number", "10"),
        ])
        .await;
}

/// The whole database as `pg_dump` writes it, followed by everything binary in it as it is.
fn dump(database: &str) -> Vec<u8> {
    let container =
        std::env::var("DAZE_PG_CONTAINER").unwrap_or_else(|_| "daze-test-postgres".into());
    let output = std::process::Command::new("docker")
        .args(["exec", &container, "pg_dump", "-U", "daze", database])
        .output()
        .expect("docker, to run pg_dump in the database's container");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut dump = output.stdout;
    // `bytea` is written as `\x` and hexadecimal, also within arrays.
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

#[tokio::test]
async fn a_stolen_database_has_nothing_a_user_wrote_and_no_key() {
    let server = Server::start().await;
    let mut needles = session(&server).await;
    let invite = server.invite().await;
    needles.push(Needle::new("an invite code", invite.as_bytes()));
    needles.push(Needle::new(
        "an invite code without its dashes",
        invite.replace('-', "").as_bytes(),
    ));
    let stolen = dump(&server.db.name);

    // First, that what is there would be found: a device's ID, the wrapped keys, a push token.
    let device: Vec<u8> = sqlx::query_scalar("SELECT device_id FROM devices LIMIT 1")
        .fetch_one(&server.db.pool)
        .await
        .unwrap();
    assert!(Needle::new("a device's ID", &device).is_in(&stolen));
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT sealed FROM alerts LIMIT 1")
        .fetch_one(&server.db.pool)
        .await
        .unwrap();
    assert!(Needle::new("an encrypted alert", &sealed).is_in(&stolen));
    assert!(server.count("SELECT count(*) FROM records").await > 0);

    assert_none(&needles, &stolen, "the dump");

    // And that each would be found if the server had stored it, as it is or in Base64.
    for needle in &needles {
        for before in 0..3 {
            let text = [&b"xyz"[..before], &needle.forms[0], &b"xyz"[..]].concat();
            assert!(needle.is_in(STANDARD_NO_PAD.encode(text).as_bytes()));
        }
        sqlx::query("INSERT INTO invites (code_hash, created_at) VALUES ($1, 0)")
            .bind([&b"before"[..], &needle.forms[0], &b"after"[..]].concat())
            .execute(&server.db.pool)
            .await
            .unwrap();
    }
    let leaky = dump(&server.db.name);
    for needle in &needles {
        assert!(needle.is_in(&leaky), "{} would go unnoticed", needle.name);
    }
}

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl MakeWriter<'_> for Captured {
    type Writer = Self;

    fn make_writer(&self) -> Self {
        self.clone()
    }
}

impl Captured {
    /// Records what this thread logs, exactly as the binary does.
    fn start(level: &str) -> (Self, tracing::subscriber::DefaultGuard) {
        let captured = Self::default();
        let subscriber = tracing_subscriber::fmt()
            .json()
            .flatten_event(true)
            .with_env_filter(logging::filter(level))
            .with_writer(captured.clone())
            .finish();
        (captured, tracing::subscriber::set_default(subscriber))
    }

    fn take(&self) -> Vec<u8> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

#[tokio::test]
async fn the_log_has_no_secret_no_content_and_nobodys_address() {
    let (log, _guard) = Captured::start("trace");
    let server = Server::start_with(|config| {
        config.client_address_header = Some("x-real-ip".parse().unwrap());
    })
    .await;
    let mut needles = session(&server).await;

    let (account, phone) = server.account_with_phone().await;
    account
        .publish_one("event", server.now(), server.now() + 900)
        .await;
    let pushed = server.send_due().await;
    let sealed = alert_of(pushed.last().unwrap()).sealed;
    needles.push(Needle::new("an encrypted alert", &sealed.0));
    needles.push(Needle::new("a push token", token(&phone).as_bytes()));
    needles.push(Needle::new(
        "half a push token",
        &token(&phone).as_bytes()[..32],
    ));
    needles.push(Needle::new("an account's ID", &account.id().0));
    needles.push(Needle::new("a device's whole ID", &phone.id().0));
    let invite = server.invite().await;
    needles.push(Needle::new("an invite code", invite.as_bytes()));
    let mac = server.device(Platform::Macos);
    let new = NewAccount::make(&mac, Some(invite));
    mac.post("/v1/accounts", &new.request).await.done();

    // With addresses, a wrong signature, a body that doesn't parse and a path with an ID.
    let mut draft = phone.draft("POST", "/v1/records", b"marker-body {".to_vec());
    for _ in 0..2 {
        let mut request = draft.sign(&phone.keys);
        let peer: std::net::SocketAddr = "203.0.113.77:4321".parse().unwrap();
        request.extensions_mut().insert(ConnectInfo(peer));
        request
            .headers_mut()
            .insert("x-real-ip", "198.51.100.88".parse().unwrap());
        phone.send_raw(request).await;
        draft.nonce[0] ^= 1;
        draft.host = "marker-host.example".into();
    }
    needles.push(Needle::new("the proxy's address", b"203.0.113.77"));
    needles.push(Needle::new("a client's address", b"198.51.100.88"));
    phone
        .get(&format!("/v1/records/{}", RecordId([0xAB; 16])))
        .await
        .error(ErrorCode::NotFound);
    needles.push(Needle::new("a record's ID", &[0xAB; 16]));

    let text = log.take();
    let has = |part: &str| String::from_utf8_lossy(&text).contains(part);
    for expected in [
        "\"route\":\"/v1/records/{record_id}\"",
        "an alert was sent",
        "a push token is not valid in the environment",
        "a notice from Google",
        "an account was created",
        "a rotation was committed",
    ] {
        assert!(has(expected), "the log lacks {expected}");
    }
    assert_none(&needles, &text, "the log");

    // That it would be noticed.
    tracing::info!("this is marker-text");
    assert!(needles[0].is_in(&log.take()));
}

/// Google's requests are the only ones that carry something readable about a user.
#[tokio::test]
async fn googles_calendar_id_is_not_logged_even_when_things_go_wrong() {
    let (log, _guard) = Captured::start("trace");
    let server = Server::start().await;
    let account = server.account().await;
    let channel = ChannelId([0xC4; 16]);
    let request = PutChannelRequest {
        calendar_id: account.calendar(GOOGLE_CALENDAR),
        token: Sensitive(CHANNEL_TOKEN.into()),
        expires_at: NOW + 1000,
    };
    account
        .mac
        .put(&format!("/v1/channels/{channel}"), &request)
        .await
        .done();
    log.take();
    google_notice(&server, channel, CHANNEL_TOKEN).await;
    google_notice(&server, channel, "marker-wrong-token").await;
    sqlx::query("ALTER TABLE channels RENAME TO gone")
        .execute(&server.db.pool)
        .await
        .unwrap();
    google_notice(&server, channel, CHANNEL_TOKEN).await;
    server.db.pool.close().await;
    google_notice(&server, channel, CHANNEL_TOKEN).await;

    let text = log.take();
    let lines = String::from_utf8(text.clone()).unwrap();
    for expected in [
        "passed on",
        "unknown channel",
        "a notice from Google was lost",
    ] {
        assert!(lines.contains(expected), "the log lacks {expected}");
    }
    let needles = [
        Needle::new("a marker", b"marker-"),
        Needle::new("the calendar's ID", GOOGLE_CALENDAR.as_bytes()),
        Needle::new("Google's address for it", b"googleapis"),
        Needle::new("the channel's ID", &channel.0),
        Needle::new("a header's name", b"x-goog-"),
        Needle::new("a header's name", b"X-Goog-"),
    ];
    assert_none(&needles, &text, "the log");
}

#[tokio::test]
async fn without_a_level_the_log_still_says_what_the_server_does() {
    let (log, _guard) = Captured::start("");
    Server::start().await.account().await;
    let text = String::from_utf8(log.take()).unwrap();
    assert!(text.contains("an account was created"));
}
