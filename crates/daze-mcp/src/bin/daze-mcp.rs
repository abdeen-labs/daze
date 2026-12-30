//! The program that an MCP client starts. It passes lines between the client and Daze, and knows
//! nothing about calendars. Standard output holds only protocol messages: anything else goes to
//! standard error, which clients keep in their logs.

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

/// Without it the program has no bundle identifier, and macOS doesn't start it in a sandbox.
#[cfg(target_os = "macos")]
#[used]
#[unsafe(link_section = "__TEXT,__info_plist")]
static INFO_PLIST: [u8; include_bytes!("../../Info.plist").len()] =
    *include_bytes!("../../Info.plist");

/// How long Daze may take to start. Clients give up on a server after 30 seconds or more.
const LAUNCH_TIME: Duration = Duration::from_secs(20);
/// The same if it runs already, which is only of use while it is still starting.
const ANSWER_TIME: Duration = Duration::from_secs(6);
const RETRY: Duration = Duration::from_millis(200);
/// How long answers may still take after the client has closed its side.
const LAST_ANSWERS: Duration = Duration::from_secs(10);
/// How long to go on telling a client what is wrong.
const LAST_WORDS: Duration = Duration::from_secs(10);
/// The longest request that is read while there is no connection.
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
    // Standard input is read on a thread that can't be interrupted, and returning would wait
    // for it.
    std::process::exit(i32::from(code != ExitCode::SUCCESS))
}

async fn connect() -> Result<TcpStream, String> {
    let token = env::var(TOKEN_VARIABLE).map_err(|_| {
        format!(
            "{TOKEN_VARIABLE} isn't set. Add this assistant in Daze, under Settings > \
             Assistants, and copy the setup it shows."
        )
    })?;
    let token = Token::parse(&token).ok_or_else(|| {
        format!(
            "{TOKEN_VARIABLE} isn't a whole token. Copy the setup again from Daze, under \
             Settings > Assistants."
        )
    })?;
    let port = match env::var(PORT_VARIABLE) {
        Ok(port) => port
            .parse()
            .map_err(|_| format!("{PORT_VARIABLE} isn't a port number."))?,
        Err(_) => DEFAULT_PORT,
    };

    let mut stream = reach(port).await?;
    stream.set_nodelay(true).map_err(|e| e.to_string())?;
    match wire::greet(&mut stream, &token, port).await {
        Ok(()) => Ok(stream),
        Err(WireError::Closed) => Err(
            "Daze doesn't accept this assistant. It may have been removed. Add it again in \
             Daze, under Settings > Assistants, and copy the new setup."
                .to_string(),
        ),
        Err(WireError::WrongProof | WireError::NotDaze | WireError::TimedOut) => Err(format!(
            "Another program is using port {port}, or this token isn't from this copy of \
             Daze. The token wasn't sent to it. See Settings > Assistants in Daze."
        )),
        Err(error) => Err(format!("The connection to Daze failed: {error}.")),
    }
}

/// Connects to Daze, starting it if nothing listens.
async fn reach(port: u16) -> Result<TcpStream, String> {
    let address = (Ipv4Addr::LOCALHOST, port);
    if let Ok(stream) = TcpStream::connect(address).await {
        return Ok(stream);
    }
    let time = if is_running(APP_PROCESS) {
        ANSWER_TIME
    } else {
        let app = own_app().ok_or(
            "Daze isn't running, and this helper isn't inside Daze.app, so it can't start it.",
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
        "Daze didn't answer on port {port}. Open Daze and check under Settings > Assistants \
         that assistants are on, and that this is the port shown there."
    ))
}

/// The name of the app's process.
const APP_PROCESS: &str = "Daze";

/// Whether this user has a process with that name. macOS treats opening an app that runs as a
/// click on its icon in the Dock, so Daze would come to the front each time that a client starts
/// while assistants are off.
#[cfg(target_os = "macos")]
fn is_running(name: &str) -> bool {
    // The sandbox leaves no other way to find out. The `libc` crate doesn't have the type of the
    // records, `struct kinfo_proc`, whose layout is part of the system's binary interface.
    const RECORD: usize = 648;
    const NAME: std::ops::Range<usize> = 243..260;
    // SAFETY: `getuid` has no requirements.
    let user = unsafe { libc::getuid() };
    let mut query = [
        libc::CTL_KERN,
        libc::KERN_PROC,
        libc::KERN_PROC_UID,
        user.cast_signed(),
    ];
    // Room for more processes than a user can have, so that one call is enough.
    let mut records = vec![0_u8; RECORD * 16_384];
    let mut length = records.len();
    // SAFETY: `query` has the length given, and `length` is the size of `records`, which the call
    // replaces with the number of bytes it wrote.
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

/// The app that this helper is part of.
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

/// By its full path, so that it can't be another copy of Daze. In the background and hidden,
/// because the user is busy in another app. They see its window when they click its icon.
fn start(app: &Path) -> Result<(), String> {
    let status = Command::new("/usr/bin/open")
        .arg("-gj")
        .arg(app)
        .stdin(Stdio::null())
        // It must not write among the protocol's messages.
        .stdout(Stdio::null())
        .status();
    if status.is_ok_and(|status| status.success()) {
        Ok(())
    } else {
        Err("Daze isn't running and couldn't be started. Open it and try again.".to_string())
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
                    // The client has gone if this fails.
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
            // The client is done. What it asked before that still gets its answer.
            let _ = timeout(LAST_ANSWERS, answers).await;
            ExitCode::SUCCESS
        }
        () = &mut answers => {
            eprintln!("daze-mcp: Daze closed the connection.");
            ExitCode::FAILURE
        }
    }
}

/// Answers the client's requests with the problem. A program that only exits leaves its user with
/// "server disconnected".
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

/// `None` at the end, and for a line that is too long to be worth an answer.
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
        // The system keeps 16 characters.
        assert!(is_running(&name[..name.len().min(16)]));
        assert!(!is_running("no-such-program"));
    }
}
