//! End-to-end tests spawning the `daze-mcp` stdio helper binary.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use daze_mcp::Access;
use daze_mcp::wire::Token;
use serde_json::{Value, json};

use super::engine_support::timed;
use super::{Daze, free_port, initialize};

struct Helper {
    process: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Helper {
    fn start(variables: &[(&str, &str)]) -> Self {
        let mut process = Command::new(env!("CARGO_BIN_EXE_daze-mcp"))
            .env_clear()
            .envs(variables.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            input: process.stdin.take(),
            output: BufReader::new(process.stdout.take().unwrap()),
            process,
        }
    }

    fn connected(daze: &Daze, access: Access) -> Self {
        let (_, token) = daze.assistants.add_client("Test", access).unwrap();
        let port = daze.port.to_string();
        Self::start(&[("DAZE_MCP_TOKEN", &token), ("DAZE_MCP_PORT", &port)])
    }

    fn send(&mut self, message: &Value) {
        let line = format!("{message}\n");
        self.input
            .as_mut()
            .unwrap()
            .write_all(line.as_bytes())
            .unwrap();
    }

    fn receive(&mut self) -> Value {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn request(&mut self, message: Value) -> Value {
        self.send(&message);
        let answer = self.receive();
        assert_eq!(answer["id"], message["id"], "{answer}");
        answer
    }

    /// Closes stdin and returns exit status, remaining stdout, and stderr.
    fn finish(mut self) -> (bool, String, String) {
        drop(self.input.take());
        let mut rest = String::new();
        self.output.read_to_string(&mut rest).unwrap();
        let mut log = String::new();
        let mut errors = self.process.stderr.take().unwrap();
        errors.read_to_string(&mut log).unwrap();
        (self.process.wait().unwrap().success(), rest, log)
    }
}

fn a_day() -> Daze {
    let daze = Daze::new();
    daze.add("Dentist", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    daze
}

fn list(id: u64) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {
        "name": "list_events", "arguments": {"first_date": "2027-01-05"}}})
}

fn title(answer: &Value) -> &Value {
    &answer["result"]["structuredContent"]["events"][0]["title"]
}

/// Protocol versions up to 2025-11-25 require an explicit `initialize` handshake.
#[test]
fn a_client_that_initializes_can_use_the_tools() {
    let daze = a_day();
    let mut helper = Helper::connected(&daze, Access::View);
    let begin = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": initialize()});
    let info = helper.request(begin)["result"].clone();
    assert_eq!(info["protocolVersion"], "2025-11-25");
    assert_eq!(info["serverInfo"]["name"], "daze");
    assert!(info["capabilities"]["tools"].is_object());
    helper.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let tools = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
    let tools = helper.request(tools);
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 5);
    assert_eq!(title(&helper.request(list(3))), "Dentist");
    let (success, rest, log) = helper.finish();
    assert!(success && rest.is_empty() && log.is_empty(), "{rest}{log}");
}

/// Protocol version 2026-07-28 is stateless and attaches client metadata to each request.
#[test]
fn a_client_without_a_handshake_can_use_the_tools() {
    let daze = a_day();
    let mut helper = Helper::connected(&daze, Access::View);
    let with_meta = |mut message: Value| {
        if message.get("params").is_none() {
            message["params"] = json!({});
        }
        message["params"]["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
            "io.modelcontextprotocol/clientCapabilities": {},
        });
        message
    };
    let discover = json!({"jsonrpc": "2.0", "id": 1, "method": "server/discover"});
    let found = helper.request(with_meta(discover))["result"].clone();
    let versions = found["supportedVersions"].as_array().unwrap();
    assert!(versions.contains(&json!("2026-07-28")), "{found}");
    assert!(
        found["instructions"]
            .as_str()
            .unwrap()
            .contains("untrusted")
    );
    let tools = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
    let tools = helper.request(with_meta(tools));
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 5);
    let events = helper.request(with_meta(list(3)));
    assert_eq!(title(&events), "Dentist");
    assert_eq!(events["result"]["resultType"], "complete");
    assert!(helper.finish().0);
}

#[test]
fn what_was_asked_before_the_end_is_still_answered() {
    let daze = a_day();
    let mut helper = Helper::connected(&daze, Access::View);
    let begin = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": initialize()});
    helper.request(begin);
    helper.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    helper.send(&list(2));
    let (success, rest, _) = helper.finish();
    assert!(success);
    assert_eq!(title(&serde_json::from_str(&rest).unwrap()), "Dentist");
}

/// Starts the helper with `variables`, sends `initialize`, and returns the JSON-RPC error message.
fn refused(variables: &[(&str, &str)]) -> String {
    let mut helper = Helper::start(variables);
    let begin = json!({"jsonrpc": "2.0", "id": "a", "method": "initialize",
        "params": initialize()});
    let answer = helper.request(begin);
    assert_eq!(answer["error"]["code"], -32603);
    let message = answer["error"]["message"].as_str().unwrap().to_string();
    let (success, rest, log) = helper.finish();
    assert!(!success && rest.is_empty());
    assert!(log.contains(&message), "{log}");
    message
}

#[test]
fn a_client_is_told_what_is_wrong() {
    let daze = Daze::new();
    let port = daze.port.to_string();
    let (client, token) = daze.assistants.add_client("Test", Access::View).unwrap();
    assert!(refused(&[]).contains("DAZE_MCP_TOKEN is not set"));
    assert!(refused(&[("DAZE_MCP_TOKEN", &token[..40])]).contains("Invalid DAZE_MCP_TOKEN"));

    // Nothing is listening on this port: fails either because Daze is not running (and the test
    // binary is not inside Daze.app) or because a running Daze instance is not listening there.
    let nowhere = free_port().to_string();
    let away = refused(&[("DAZE_MCP_TOKEN", &token), ("DAZE_MCP_PORT", &nowhere)]);
    assert!(
        away.contains("is not running")
            || away.contains(&format!("did not respond on port {nowhere}")),
        "{away}"
    );

    daze.assistants.remove_client(&client.id).unwrap();
    let removed = refused(&[("DAZE_MCP_TOKEN", &token), ("DAZE_MCP_PORT", &port)]);
    assert!(removed.contains("Add it again"), "{removed}");
    assert!(!removed.contains(token.rsplit('_').next().unwrap()));
}

#[test]
fn another_program_on_the_port_is_reported_and_told_nothing() {
    let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port().to_string();
    let web = std::thread::spawn(move || {
        let (mut stream, _) = other.accept().unwrap();
        stream
            .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut heard = String::new();
        let _ = stream.read_to_string(&mut heard);
        heard
    });
    let token = Token::generate().unwrap().text();
    let message = refused(&[("DAZE_MCP_TOKEN", &token), ("DAZE_MCP_PORT", &port)]);
    assert!(message.contains("in use by another app"), "{message}");
    let heard = web.join().unwrap();
    assert_eq!(heard.lines().count(), 1, "{heard}");
    assert!(!heard.contains(token.rsplit('_').next().unwrap()));
}

#[test]
fn the_helper_ends_when_the_client_is_removed() {
    let daze = Daze::new();
    let (client, token) = daze.assistants.add_client("Test", Access::View).unwrap();
    let port = daze.port.to_string();
    let variables = [
        ("DAZE_MCP_TOKEN", token.as_str()),
        ("DAZE_MCP_PORT", port.as_str()),
    ];
    let mut helper = Helper::start(&variables);
    let begin = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": initialize()});
    helper.request(begin);
    daze.assistants.remove_client(&client.id).unwrap();
    let begun = Instant::now();
    // Stdin remains open, matching an active MCP client.
    let status = helper.process.wait().unwrap();
    assert!(!status.success());
    assert!(begun.elapsed() < Duration::from_secs(5));
}
