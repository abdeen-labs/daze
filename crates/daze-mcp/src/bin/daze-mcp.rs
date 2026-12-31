//! Stdio bridge binary spawned by MCP clients.
//! Forwards JSON-RPC lines between stdio and the running Daze app over loopback.
//! Stdout is reserved strictly for protocol messages; diagnostics go to stderr.

use std::env;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use daze_mcp::wire::{self, DEFAULT_PORT, PORT_VARIABLE, TOKEN_VARIABLE, Token, WireError};
use tokio::io::{
    AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Stdin, copy, stdin, stdout,
};
use tokio::net::TcpStream;
use tokio::time::{Instant, sleep, timeout};

/// Embeds an Info.plist so the binary has a bundle identifier under macOS sandboxing.
#[cfg(target_os = "macos")]
#[used]
#[unsafe(link_section = "__TEXT,__info_plist")]
static INFO_PLIST: [u8; include_bytes!("../../Info.plist").len()] =
    *include_bytes!("../../Info.plist");

/// Maximum wait for Daze to launch and bind its listener.
const LAUNCH_TIME: Duration = Duration::from_secs(20);
/// Wait budget when Daze is already running (e.g., still starting up).
const ANSWER_TIME: Duration = Duration::from_secs(6);
const RETRY: Duration = Duration::from_millis(200);
/// Grace period to flush in-flight responses after the client closes stdin.
const LAST_ANSWERS: Duration = Duration::from_secs(10);
/// How long to keep replying with a connection error before exiting.
const LAST_WORDS: Duration = Duration::from_secs(10);
/// Maximum JSON-RPC request size accepted while reporting a connection error.
const MAX_LINE: u64 = 1024 * 1024;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let code = match connect().await {
        Ok(stream) => pass_through(stream).await,
        Err(problem) => {
            eprintln!("daze-mcp: {problem}");
            explain(&problem).await;
            ExitCode::FAILURE
        }
    };
    // Stdin reads run on a blocking thread that cannot be canceled; exit explicitly.
    std::process::exit(i32::from(code != ExitCode::SUCCESS))
}

async fn connect() -> Result<TcpStream, String> {
    let token = env::var(TOKEN_VARIABLE).map_err(|_| {
        format!(
            "{TOKEN_VARIABLE} is not set. Add this assistant in Daze under Settings > \
             Assistants and copy the generated configuration."
        )
    })?;
    let token = Token::parse(&token).ok_or_else(|| {
        format!(
            "Invalid {TOKEN_VARIABLE}. Copy the configuration again from Daze under Settings > \
             Assistants."
        )
    })?;
    let port = match env::var(PORT_VARIABLE) {
        Ok(port) => port
            .parse()
            .map_err(|_| format!("Invalid {PORT_VARIABLE}: expected a port number."))?,
        Err(_) => DEFAULT_PORT,
    };

    let mut stream = reach(port).await?;
    stream.set_nodelay(true).map_err(|e| e.to_string())?;
    match wire::greet(&mut stream, &token, port).await {
        Ok(()) => Ok(stream),
        Err(WireError::Closed) => Err(
            "Daze rejected this assistant. It may have been removed. Add it again in Daze under \
             Settings > Assistants and copy the new configuration."
                .to_string(),
        ),
        Err(WireError::WrongProof | WireError::NotDaze | WireError::TimedOut) => Err(format!(
            "Port {port} is in use by another app, or this token does not belong to this build of \
             Daze. The token was not sent. Check Settings > Assistants in Daze."
        )),
        Err(error) => Err(format!("Failed to connect to Daze: {error}.")),
    }
}

/// Connects to Daze on localhost, launching Daze.app if it is not running.
async fn reach(port: u16) -> Result<TcpStream, String> {
    let address = (Ipv4Addr::LOCALHOST, port);
    if let Ok(stream) = TcpStream::connect(address).await {
        return Ok(stream);
    }
    let time = if is_running(APP_PROCESS) {
        ANSWER_TIME
    } else {
        let app = own_app().ok_or(
            "Daze is not running, and this helper is not inside Daze.app so it cannot launch Daze.",
        )?;
        start(&app)?;
        LAUNCH_TIME
    };
    let deadline = Instant::now() + time;
    while Instant::now() < deadline {
        sleep(RETRY).await;
        if let Ok(stream) = TcpStream::connect(address).await {
            return Ok(stream);
        }
    }
    Err(format!(
        "Daze did not respond on port {port}. Open Daze and verify under Settings > Assistants \
         that assistants are enabled and using this port."
    ))
}

/// Process name for the Daze macOS app.
const APP_PROCESS: &str = "Daze";

/// Checks whether the current user has a running process with `name`.
/// Launching an already-running app via `/usr/bin/open` brings it to the foreground, so we check
/// first to avoid stealing focus when assistants are disabled.
#[cfg(target_os = "macos")]
fn is_running(name: &str) -> bool {
    // Under App Sandbox, sysctl is the only reliable way to inspect user processes.
    // `libc` does not expose `struct kinfo_proc`, whose layout is part of the macOS ABI.
    const RECORD: usize = 648;
    const NAME: std::ops::Range<usize> = 243..260;
    // SAFETY: `getuid` has no preconditions.
    let user = unsafe { libc::getuid() };
    let mut query = [
        libc::CTL_KERN,
        libc::KERN_PROC,
        libc::KERN_PROC_UID,
        user.cast_signed(),
    ];
    // Allocate enough room for all processes owned by the user in a single call.
    let mut records = vec![0_u8; RECORD * 16_384];
    let mut length = records.len();
    // SAFETY: `query` has 4 elements and `length` is initialized to the size of `records`.
    let result = unsafe {
        libc::sysctl(
            query.as_mut_ptr(),
            4,
            records.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    result == 0
        && records[..length]
            .as_chunks::<RECORD>()
            .0
            .iter()
            .any(|record| {
                let bytes = record[NAME].split(|&byte| byte == 0).next();
                bytes == Some(name.as_bytes())
            })
}

#[cfg(not(target_os = "macos"))]
fn is_running(_: &str) -> bool {
    false
}

/// Locates the enclosing `.app` bundle for this helper binary.
fn own_app() -> Option<PathBuf> {
    app_around(&env::current_exe().ok()?.canonicalize().ok()?)
}

fn app_around(helper: &Path) -> Option<PathBuf> {
    let helpers = helper
        .parent()
        .filter(|it| it.ends_with("Contents/Helpers"))?;
    let app = helpers.parent()?.parent()?;
    (app.extension()? == "app").then(|| app.to_path_buf())
}

/// Launches the enclosing Daze.app bundle in the background (`-gj`) so it does not steal focus.
fn start(app: &Path) -> Result<(), String> {
    let status = Command::new("/usr/bin/open")
        .arg("-gj")
        .arg(app)
        .stdin(Stdio::null())
        // Keep stdout clean for MCP protocol traffic.
        .stdout(Stdio::null())
        .status();
    if status.is_ok_and(|status| status.success()) {
        Ok(())
    } else {
        Err("Daze is not running and could not be launched. Open Daze and try again.".to_string())
    }
}

async fn pass_through(stream: TcpStream) -> ExitCode {
    let (mut from_app, mut to_app) = stream.into_split();
    let requests = async {
        let sent = copy(&mut stdin(), &mut to_app).await;
        let _ = to_app.shutdown().await;
        sent
    };
    let answers = async {
        let mut out = stdout();
        let mut buffer = vec![0; 64 * 1024];
        loop {
            match from_app.read(&mut buffer).await {
                Ok(0) | Err(_) => return,
                Ok(count) => {
                    // Client closed stdout.
                    if out.write_all(&buffer[..count]).await.is_err() || out.flush().await.is_err()
                    {
                        return;
                    }
                }
            }
        }
    };
    tokio::pin!(answers);
    tokio::select! {
        _ = requests => {
            // Client closed stdin; allow in-flight responses to finish.
            let _ = timeout(LAST_ANSWERS, answers).await;
            ExitCode::SUCCESS
        }
        () = &mut answers => {
            eprintln!("daze-mcp: Daze closed the connection.");
            ExitCode::FAILURE
        }
    }
}

/// Responds to incoming JSON-RPC requests with the connection error instead of exiting silently
/// with a generic "server disconnected" error.
async fn explain(problem: &str) {
    let mut input = BufReader::new(stdin());
    let _ = timeout(LAST_WORDS, async {
        while let Some(line) = next_line(&mut input).await {
            let request: serde_json::Value = serde_json::from_slice(&line).unwrap_or_default();
            let Some(id) = request
                .get("id")
                .filter(|_| request.get("method").is_some())
            else {
                continue;
            };
            let answer = serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32603, "message": problem },
            });
            let mut out = stdout();
            if out
                .write_all(format!("{answer}\n").as_bytes())
                .await
                .is_err()
            {
                return;
            }
            let _ = out.flush().await;
        }
    })
    .await;
}

/// Reads one newline-terminated line, returning `None` on EOF or if it exceeds `MAX_LINE`.
async fn next_line(input: &mut BufReader<Stdin>) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    let read = input.take(MAX_LINE).read_until(b'\n', &mut line).await;
    (read.ok()? > 0 && line.ends_with(b"\n")).then_some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_app_around_the_helper_is_started() {
        let app = |path: &str| app_around(Path::new(path));
        assert_eq!(
            app("/Applications/Daze.app/Contents/Helpers/daze-mcp"),
            Some(PathBuf::from("/Applications/Daze.app"))
        );
        assert_eq!(app("/Applications/Daze.app/Contents/daze-mcp"), None);
        assert_eq!(app("/tmp/target/debug/daze-mcp"), None);
        assert_eq!(app("/tmp/Contents/Helpers/daze-mcp"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_running_program_is_found_by_its_name() {
        let this = env::current_exe().unwrap();
        let name = this.file_name().unwrap().to_str().unwrap();
        // macOS truncates process names in kinfo_proc to 16 bytes.
        assert!(is_running(&name[..name.len().min(16)]));
        assert!(!is_running("no-such-program"));
    }
}
