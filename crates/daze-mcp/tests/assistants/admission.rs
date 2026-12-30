//! Who gets in, and what the others learn.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use daze_core::platform::SecretStore;
use daze_mcp::wire::{self, Token, WireError};
use daze_mcp::{Access, Status};
use serde_json::json;

use super::{Daze, free_port, runtime};

fn plain(port: u16) -> TcpStream {
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    stream
}

/// Everything the app says before it closes the connection. A reset also ends it.
fn answer_to(port: u16, bytes: &[u8]) -> Vec<u8> {
    let mut stream = plain(port);
    let _ = stream.write_all(bytes);
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    answer
}

#[test]
fn a_token_that_daze_did_not_make_gets_nowhere() {
    let daze = Daze::new();
    let (_, right) = daze.assistants.add_client("Test", Access::View).unwrap();
    // The right client with another secret. The app proves itself, and the helper sees that it
    // can't be talking to the Daze this token is from.
    let end = right.len() - 1;
    let last = if right.ends_with('0') { "1" } else { "0" };
    let forged = format!("{}{last}", &right[..end]);
    assert!(matches!(
        daze.greet(&forged, daze.port),
        Err(WireError::WrongProof)
    ));
    // A client that Daze doesn't know at all.
    let unknown = Token::generate().unwrap().text();
    assert!(matches!(
        daze.greet(&unknown, daze.port),
        Err(WireError::Closed)
    ));
    assert!(daze.assistants.overview().unwrap().connected.is_empty());
    assert!(daze.greet(&right, daze.port).is_ok());
}

/// Reads what a helper sends to whoever listens on the port, which is not Daze.
#[test]
fn a_program_on_the_port_learns_nothing_it_can_use() {
    let daze = Daze::new();
    let (_, token) = daze.assistants.add_client("Test", Access::Edit).unwrap();
    let secret = token.rsplit('_').next().unwrap().to_string();
    let squatter = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = squatter.local_addr().unwrap().port();
    let real = daze.port;

    // It passes everything on to Daze, hoping to end up with the connection.
    let relay = std::thread::spawn(move || {
        let (mut helper, _) = squatter.accept().unwrap();
        let mut app = plain(real);
        let mut greeting = vec![0; 256];
        let count = helper.read(&mut greeting).unwrap();
        greeting.truncate(count);
        app.write_all(&greeting).unwrap();
        let mut proof = vec![0; 256];
        let count = app.read(&mut proof).unwrap();
        helper.write_all(&proof[..count]).unwrap();
        let mut rest = Vec::new();
        let _ = helper.read_to_end(&mut rest);
        (String::from_utf8(greeting).unwrap(), rest)
    });
    assert!(matches!(
        daze.greet(&token, port),
        Err(WireError::WrongProof)
    ));
    let (greeting, rest) = relay.join().unwrap();
    assert!(greeting.starts_with("DAZE-MCP/1 "));
    assert!(!greeting.contains(&secret));
    assert!(rest.is_empty(), "the helper went on");
}

#[test]
fn a_recorded_exchange_cannot_be_played_again() {
    let daze = Daze::new();
    let (_, token) = daze.assistants.add_client("Test", Access::View).unwrap();
    let token = Token::parse(&token).unwrap();
    let port = daze.port;
    // A helper greets through a tap that keeps what it sends.
    let tap = TcpListener::bind("127.0.0.1:0").unwrap();
    let tapped = tap.local_addr().unwrap().port();
    let recorder = std::thread::spawn(move || {
        let (helper, _) = tap.accept().unwrap();
        let app = plain(port);
        let (mut from_app, mut to_helper) = (app.try_clone().unwrap(), helper.try_clone().unwrap());
        std::thread::spawn(move || std::io::copy(&mut from_app, &mut to_helper));
        let (mut from_helper, mut to_app) = (helper, app);
        let mut sent = Vec::new();
        let mut buffer = [0; 256];
        while let Ok(count) = from_helper.read(&mut buffer) {
            if count == 0 {
                break;
            }
            sent.extend_from_slice(&buffer[..count]);
            to_app.write_all(&buffer[..count]).unwrap();
        }
        sent
    });
    runtime().block_on(async {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", tapped))
            .await
            .unwrap();
        // The tap is on another port, and the proofs are about the port of the app.
        wire::greet(&mut stream, &token, port).await.unwrap();
    });
    let recorded = recorder.join().unwrap();
    assert_eq!(recorded.iter().filter(|byte| **byte == b'\n').count(), 2);

    let answer = String::from_utf8(answer_to(port, &recorded)).unwrap();
    // The app proves itself to anyone who names a client, but doesn't let this one in.
    assert_eq!(answer.lines().count(), 1);
    assert!(!answer.contains("READY"));
}

#[test]
fn a_browser_gets_no_answer() {
    let daze = Daze::new();
    let request = format!(
        "POST / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: https://example.com\r\n\
         Content-Length: 2\r\n\r\n{{}}",
        daze.port
    );
    assert!(answer_to(daze.port, request.as_bytes()).is_empty());
    // Even one that manages to put the right words into its first line.
    assert!(answer_to(daze.port, b"GET /DAZE-MCP/1 HTTP/1.1\r\n\r\n").is_empty());
}

#[test]
fn a_greeting_without_an_end_is_cut_off() {
    let daze = Daze::new();
    let mut endless = b"DAZE-MCP/1 ".to_vec();
    endless.extend(vec![b'a'; 100_000]);
    let begun = Instant::now();
    assert!(answer_to(daze.port, &endless).is_empty());
    assert!(begun.elapsed() < wire::GREETING_TIME, "it waited for more");
}

#[test]
fn strangers_that_say_nothing_are_closed_and_do_not_pile_up() {
    let daze = Daze::new();
    let mut waiting: Vec<_> = (0..40).map(|_| plain(daze.port)).collect();
    let closed_at_once = |stream: &mut TcpStream| {
        stream
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        !matches!(stream.read(&mut [0]), Err(error)
            if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut))
    };
    std::thread::sleep(Duration::from_millis(300));
    let left = waiting
        .iter_mut()
        .filter_map(|stream| (!closed_at_once(stream)).then_some(()));
    assert_eq!(left.count(), 8);
    // They have to say something within the time for greetings, and then there is room again.
    std::thread::sleep(wire::GREETING_TIME + Duration::from_secs(2));
    let (_, token) = daze.assistants.add_client("Test", Access::View).unwrap();
    assert!(daze.greet(&token, daze.port).is_ok());
}

#[test]
fn a_removed_client_is_disconnected_and_stays_out() {
    let daze = Daze::new();
    let (one, token) = daze.assistants.add_client("One", Access::Edit).unwrap();
    let mut removed = daze.connect(&token);
    let mut other = daze.client(Access::View);
    assert_eq!(daze.assistants.overview().unwrap().connected.len(), 2);

    daze.assistants.remove_client(&one.id).unwrap();
    assert!(removed.receive().is_none());
    assert!(matches!(
        daze.greet(&token, daze.port),
        Err(WireError::Closed)
    ));
    let key = format!("assistant-token/{}", one.id);
    assert!(daze.secrets.get(&key).unwrap().is_none());
    // The other one doesn't notice.
    assert!(!other.tools().is_empty());
}

#[test]
fn nothing_listens_while_it_is_off() {
    let daze = Daze::new();
    let mut client = daze.client(Access::View);
    daze.assistants.set_enabled(false).unwrap();
    assert!(client.receive().is_none());
    assert!(TcpStream::connect(("127.0.0.1", daze.port)).is_err());
    assert_eq!(daze.assistants.overview().unwrap().status, Status::Off);
    // Switching it on and off quickly doesn't leave it in its own way.
    for _ in 0..5 {
        daze.assistants.set_enabled(true).unwrap();
        assert_eq!(
            daze.assistants.overview().unwrap().status,
            Status::Listening
        );
        daze.assistants.set_enabled(false).unwrap();
    }

    // The next launch leaves it off, and one after turning it on again doesn't.
    let reopen = || {
        let secrets = daze.secrets.clone() as std::sync::Arc<dyn SecretStore>;
        let assistants = daze_mcp::Assistants::open(daze.engine.clone(), secrets).unwrap();
        assistants.start().unwrap();
        assistants.overview().unwrap().status
    };
    assert_eq!(reopen(), Status::Off);
    daze.assistants.set_enabled(true).unwrap();
    // The first one still has the port, which also shows that it wants to listen.
    assert_eq!(reopen(), Status::PortTaken);
}

#[test]
fn a_taken_port_is_reported_and_can_be_tried_again_or_changed() {
    let daze = Daze::new();
    let (_, token) = daze.assistants.add_client("Test", Access::View).unwrap();
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let taken = other.local_addr().unwrap().port();
    daze.assistants.set_port(taken).unwrap();
    assert_eq!(
        daze.assistants.overview().unwrap().status,
        Status::PortTaken
    );
    drop(other);
    daze.assistants.start().unwrap();
    assert_eq!(
        daze.assistants.overview().unwrap().status,
        Status::Listening
    );
    assert!(daze.greet(&token, taken).is_ok());

    let port = free_port();
    daze.assistants.set_port(port).unwrap();
    assert!(daze.greet(&token, port).is_ok());
}

/// Everything the user can look at later, and everything on disk.
#[test]
fn a_token_is_only_in_the_secret_store() {
    let folder = std::env::temp_dir().join(format!("daze-mcp-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let store = daze_core::store::Store::open(folder.join("daze.db")).unwrap();
    let daze = Daze::on(super::Bench::with_store(store));
    let (client, token) = daze.assistants.add_client("Test", Access::Edit).unwrap();
    let mut connected = daze.connect(&token);
    connected.ok("list_calendars", json!({}));
    let secret = token.rsplit('_').next().unwrap();
    for file in std::fs::read_dir(&folder).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        let holds = |text: &str| {
            bytes
                .windows(text.len())
                .any(|part| part == text.as_bytes())
        };
        assert!(!holds(secret));
    }
    let key = format!("assistant-token/{}", client.id);
    assert_eq!(daze.secrets.get(&key).unwrap().unwrap(), token.as_bytes());
    assert!(!format!("{:?}", daze.assistants.overview().unwrap()).contains(secret));
    drop(daze);
    std::fs::remove_dir_all(&folder).unwrap();
}
