//! End-to-end integration tests for the MCP server and `daze-mcp` helper binary
//! backed by a real `Engine` on a temporary database.

#[path = "../../../daze-core/tests/engine_support/mod.rs"]
mod engine_support;
#[allow(dead_code)]
#[path = "../../../daze-core/tests/google/fake.rs"]
mod fake;

mod admission;
mod editing;
mod free_time;
mod helper;
mod limits;
mod mirrored;
mod reading;
mod reminders;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::Duration;

use daze_core::model::CalendarId;
use daze_core::platform::SecretStore;
use daze_mcp::wire::{self, Token};
use daze_mcp::{Access, Assistants, Status};
use serde_json::{Value, json};

use engine_support::Bench;

/// Running Daze instance with the assistants server enabled.
struct Daze {
    bench: Bench,
    assistants: Assistants,
    port: u16,
}

impl std::ops::Deref for Daze {
    type Target = Bench;

    fn deref(&self) -> &Bench {
        &self.bench
    }
}

impl Daze {
    /// Starts with clock fixed to January 1, 2027 at 07:00 America/New_York.
    fn new() -> Self {
        Self::on(Bench::new())
    }

    fn on(bench: Bench) -> Self {
        let secrets = bench.secrets.clone() as Arc<dyn SecretStore>;
        let assistants = Assistants::open(bench.engine.clone(), secrets).unwrap();
        // Retry in case another test binds the port between discovery and startup.
        for _ in 0..20 {
            let port = free_port();
            assistants.set_port(port).unwrap();
            assistants.set_enabled(true).unwrap();
            if assistants.overview().unwrap().status == Status::Listening {
                return Self {
                    bench,
                    assistants,
                    port,
                };
            }
        }
        panic!("no free port");
    }

    /// Creates a new client, connects, and completes `initialize`.
    fn client(&self, access: Access) -> Client {
        let (_, token) = self.assistants.add_client("Test", access).unwrap();
        self.connect(&token)
    }

    fn connect(&self, token: &str) -> Client {
        let mut client = Client::new(self.greet(token, self.port).unwrap());
        client.initialize();
        client
    }

    fn greet(&self, token: &str, port: u16) -> Result<std::net::TcpStream, wire::WireError> {
        let token = Token::parse(token).unwrap();
        runtime().block_on(async {
            let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
            wire::greet(&mut stream, &token, port).await?;
            let stream = stream.into_std()?;
            stream.set_nonblocking(false)?;
            Ok(stream)
        })
    }

    fn calendar_named(&self, name: &str) -> CalendarId {
        let made = self.engine.create_local_calendar(name, "#336699");
        made.unwrap().id
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn free_port() -> u16 {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    socket.local_addr().unwrap().port()
}

/// Raw line-oriented MCP test client.
struct Client {
    lines: BufReader<std::net::TcpStream>,
    next: u64,
    /// Server metadata returned by `initialize`.
    server: Value,
}

impl Client {
    fn new(stream: std::net::TcpStream) -> Self {
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        Self {
            lines: BufReader::new(stream),
            next: 0,
            server: Value::Null,
        }
    }

    fn send(&mut self, message: &Value) -> std::io::Result<()> {
        let line = format!("{message}\n");
        self.lines.get_mut().write_all(line.as_bytes())
    }

    /// Returns `None` once the server closes the connection.
    fn receive(&mut self) -> Option<Value> {
        let mut line = String::new();
        match self.lines.read_line(&mut line) {
            Ok(count) if count > 0 => Some(serde_json::from_str(&line).unwrap()),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                panic!("timed out waiting for response")
            }
            _ => None,
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Option<Value> {
        self.next += 1;
        let id = self.next;
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.send(&message).ok()?;
        let answer = self.receive()?;
        assert_eq!(answer["id"], id, "{answer}");
        Some(answer)
    }

    fn initialize(&mut self) {
        let answer = self.request("initialize", initialize()).unwrap();
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .unwrap();
        self.server = answer["result"].clone();
    }

    fn tools(&mut self) -> Vec<Value> {
        let answer = self.request("tools/list", json!({})).unwrap();
        answer["result"]["tools"].as_array().unwrap().clone()
    }

    /// Invokes a tool, returning its structured payload or error message.
    fn call(&mut self, tool: &str, arguments: Value) -> Result<Value, String> {
        let params = json!({"name": tool, "arguments": arguments});
        let answer = self.request("tools/call", params).expect("response");
        let result = &answer["result"];
        assert!(result.is_object(), "{answer}");
        if result["isError"] == json!(true) {
            return Err(result["content"][0]["text"].as_str().unwrap().to_string());
        }
        // Clients that do not read structuredContent receive the same payload as JSON text.
        let text = result["content"][0]["text"].as_str().unwrap();
        let structured = result["structuredContent"].clone();
        assert_eq!(serde_json::from_str::<Value>(text).unwrap(), structured);
        Ok(structured)
    }

    fn ok(&mut self, tool: &str, arguments: Value) -> Value {
        self.call(tool, arguments)
            .unwrap_or_else(|error| panic!("{tool}: {error}"))
    }

    /// Lists events across an inclusive date range.
    fn list(&mut self, first: &str, last: &str) -> Vec<Value> {
        let range = json!({"first_date": first, "last_date": last});
        self.ok("list_events", range)["events"]
            .as_array()
            .unwrap()
            .clone()
    }

    /// Returns the ID of the unique event with `title` on `day`.
    fn id_on(&mut self, day: &str, title: &str) -> String {
        let mut events = self.list(day, day);
        events.retain(|event| event["title"] == title);
        assert_eq!(events.len(), 1, "{title} on {day}");
        text(&events[0]["id"])
    }
}

fn initialize() -> Value {
    json!({
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": {"name": "test", "version": "1"},
    })
}

fn text(value: &Value) -> String {
    value.as_str().unwrap().to_string()
}

/// Formats each event as `<start> <title>`.
fn starts(events: &[Value]) -> Vec<String> {
    let start = |event: &Value| {
        let start = event.get("start").or(event.get("first_date"));
        text(start.unwrap())
    };
    events
        .iter()
        .map(|event| format!("{} {}", start(event), text(&event["title"])))
        .collect()
}
