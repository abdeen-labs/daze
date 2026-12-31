//! Loopback TCP listener that authenticates assistant helpers and runs MCP sessions.

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use daze_core::Engine;
use daze_core::model::CalendarId;
use daze_core::platform::SecretStore;
use rmcp::service::serve_server_with_ct;
use rmcp::transport::async_rw::AsyncRwTransport;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::task::spawn_blocking;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

use crate::book::{Access, Activity, Book, Client};
use crate::session::Session;
use crate::wire::{self, ClientId, WireError};
use crate::{Error, Result};

/// Maximum concurrent unauthenticated handshakes; excess connections are dropped immediately.
const MOST_GREETINGS: usize = 8;
/// Delay before releasing a handshake slot after a failed attempt, rate-limiting retries.
const FAILED_PAUSE: Duration = Duration::from_secs(1);
/// Maximum concurrent authenticated sessions (clients may spawn one helper per window).
const MOST_SESSIONS: usize = 32;
/// Maximum JSON-RPC line length in bytes.
const MAX_LINE: usize = 256 * 1024;
const CLOSING_TIME: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Off,
    Listening,
    /// Port is already bound by another app or another instance of Daze.
    PortTaken,
    /// Binding the listener failed for another OS reason.
    Failed,
}

/// Snapshot of assistant settings and runtime state for the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overview {
    /// Whether the user enabled assistants. See `status` for actual listener state.
    pub enabled: bool,
    pub status: Status,
    pub port: u16,
    pub clients: Vec<Client>,
    /// Client IDs with at least one active session.
    pub connected: Vec<String>,
    /// Calendars explicitly hidden by the user.
    pub hidden_calendars: Vec<CalendarId>,
    /// Calendars held back pending [`Assistants::set_calendar_hidden`] because a hidden iCloud
    /// calendar is missing and may have returned under a new ID.
    pub undecided_calendars: Vec<CalendarId>,
    /// Reminder list IDs shared with assistants (still subject to visibility in Daze).
    pub shared_reminder_lists: Vec<String>,
    /// Recent tool invocations, newest first.
    pub activity: Vec<Activity>,
}

/// MCP server controller and settings store. Dropping stops the listener.
pub struct Assistants {
    shared: Arc<Shared>,
    /// Serializes enable/disable and port changes.
    listener: Mutex<Listener>,
}

struct Listener {
    status: Status,
    running: Option<Running>,
}

struct Running {
    /// Cancels the listener and all active sessions.
    stop: CancellationToken,
    /// Signals when the listener socket has been dropped.
    closed: Receiver<()>,
}

struct Shared {
    book: Arc<Book>,
    greetings: Arc<Semaphore>,
    sessions: Mutex<HashMap<u64, Connection>>,
    next_session: AtomicU64,
}

struct Connection {
    client: ClientId,
    stop: CancellationToken,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Assistants {
    /// Loads settings without starting the listener until [`Assistants::start`] is called.
    pub fn open(engine: Arc<Engine>, secrets: Arc<dyn SecretStore>) -> Result<Self> {
        Ok(Self {
            shared: Arc::new(Shared {
                book: Arc::new(Book::open(engine, secrets)?),
                greetings: Arc::new(Semaphore::new(MOST_GREETINGS)),
                sessions: Mutex::default(),
                next_session: AtomicU64::new(0),
            }),
            listener: Mutex::new(Listener {
                status: Status::Off,
                running: None,
            }),
        })
    }

    pub fn overview(&self) -> Result<Overview> {
        let sharing = self.shared.book.sharing()?;
        let settings = self.shared.book.settings();
        let mut connected: Vec<String> = lock(&self.shared.sessions)
            .values()
            .map(|session| session.client.as_str().to_string())
            .collect();
        connected.sort();
        connected.dedup();
        Ok(Overview {
            enabled: settings.enabled,
            status: lock(&self.listener).status,
            port: settings.port,
            clients: settings.clients,
            connected,
            hidden_calendars: sharing.hidden,
            undecided_calendars: sharing.undecided,
            shared_reminder_lists: settings.reminder_lists,
            activity: self.shared.book.activity(),
        })
    }

    /// Returns the configured loopback port.
    pub fn port(&self) -> u16 {
        self.shared.book.settings().port
    }

    /// Starts listening if enabled and not already running. Call at launch or to retry after
    /// [`Status::PortTaken`].
    pub fn start(&self) -> Result<()> {
        let mut listener = lock(&self.listener);
        self.listen(&mut listener)
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<()> {
        let mut listener = lock(&self.listener);
        self.shared.book.change(|settings| {
            settings.enabled = enabled;
            Ok(())
        })?;
        if !enabled {
            listener.end();
        }
        self.listen(&mut listener)
    }

    /// Updates the listener port and closes existing connections.
    pub fn set_port(&self, port: u16) -> Result<()> {
        if port < 1024 {
            return Err(Error::ReservedPort);
        }
        let mut listener = lock(&self.listener);
        self.shared.book.change(|settings| {
            settings.port = port;
            Ok(())
        })?;
        listener.end();
        self.listen(&mut listener)
    }

    /// Creates a client and returns its one-time token.
    pub fn add_client(&self, name: &str, access: Access) -> Result<(Client, String)> {
        let (client, token) = self.shared.book.add_client(name, access)?;
        Ok((client, token.text()))
    }

    /// Updates a client's access level, taking effect on its next tool call.
    pub fn set_access(&self, id: &str, access: Access) -> Result<()> {
        self.shared.book.change(|settings| {
            let client = settings.clients.iter_mut().find(|client| client.id == id);
            client.ok_or(Error::UnknownClient)?.access = access;
            Ok(())
        })
    }

    /// Revokes a client's token and disconnects its active sessions.
    pub fn remove_client(&self, id: &str) -> Result<()> {
        self.shared.book.remove_client(id)?;
        for session in lock(&self.shared.sessions).values() {
            if session.client.as_str() == id {
                session.stop.cancel();
            }
        }
        Ok(())
    }

    pub fn set_calendar_hidden(&self, id: &CalendarId, hidden: bool) -> Result<()> {
        self.shared.book.set_hidden(id, hidden)
    }

    /// Updates reminder list sharing, taking effect on the next tool call. Clients see updated
    /// tool availability when they list tools.
    pub fn set_reminder_list_shared(&self, id: &str, shared: bool) -> Result<()> {
        self.shared.book.set_reminder_list_shared(id, shared)
    }

    pub fn clear_activity(&self) -> Result<()> {
        self.shared.book.clear_activity()
    }

    fn listen(&self, listener: &mut Listener) -> Result<()> {
        let settings = self.shared.book.settings();
        if !settings.enabled || listener.running.is_some() {
            return Ok(());
        }
        let runtime = self.shared.book.engine().runtime()?;
        let socket = {
            let _runtime = runtime.enter();
            bind(settings.port)
        };
        match socket {
            Ok(socket) => {
                let stop = CancellationToken::new();
                let (open, closed) = channel();
                let accept = accept(self.shared.clone(), socket, settings.port, stop.clone());
                runtime.spawn(async move {
                    accept.await;
                    drop(open);
                });
                listener.running = Some(Running { stop, closed });
                listener.status = Status::Listening;
            }
            Err(error) => {
                log::warn!("failed to listen for assistants: {}", error.kind());
                listener.status = if error.kind() == io::ErrorKind::AddrInUse {
                    Status::PortTaken
                } else {
                    Status::Failed
                };
            }
        }
        Ok(())
    }
}

impl Listener {
    /// Cancels the listener and waits for the port to be released.
    fn end(&mut self) {
        if let Some(running) = self.running.take() {
            running.stop.cancel();
            let _ = running.closed.recv_timeout(CLOSING_TIME);
        }
        self.status = Status::Off;
    }
}

impl Drop for Assistants {
    fn drop(&mut self) {
        if let Some(running) = &lock(&self.listener).running {
            running.stop.cancel();
        }
    }
}

/// Binds strictly to loopback (`127.0.0.1`) so remote hosts cannot connect.
fn bind(port: u16) -> io::Result<TcpListener> {
    let socket = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))?;
    socket.set_nonblocking(true)?;
    TcpListener::from_std(socket)
}

async fn accept(shared: Arc<Shared>, socket: TcpListener, port: u16, stop: CancellationToken) {
    loop {
        let accepted = tokio::select! {
            () = stop.cancelled() => return,
            accepted = socket.accept() => accepted,
        };
        let Ok((stream, _)) = accepted else {
            // Back off briefly on accept errors (e.g., file descriptor exhaustion) to avoid a tight spin.
            sleep(Duration::from_millis(200)).await;
            continue;
        };
        let Ok(place) = shared.greetings.clone().try_acquire_owned() else {
            continue;
        };
        let (shared, stop) = (shared.clone(), stop.child_token());
        tokio::spawn(async move {
            let ending = stop.clone();
            let admitted = tokio::select! {
                () = ending.cancelled() => return,
                admitted = shared.admit(stream, port) => admitted,
            };
            match admitted {
                Ok((stream, client)) => {
                    drop(place);
                    shared.serve(stream, client, stop).await;
                }
                Err(error) => {
                    log::warn!("rejected assistant connection: {error}");
                    tokio::select! {
                        () = ending.cancelled() => {}
                        () = sleep(FAILED_PAUSE) => {}
                    }
                    drop(place);
                }
            }
        });
    }
}

impl Shared {
    /// Runs the wire handshake; drops the connection on error.
    async fn admit(
        &self,
        mut stream: TcpStream,
        port: u16,
    ) -> std::result::Result<(TcpStream, ClientId), WireError> {
        stream.set_nodelay(true)?;
        let book = self.book.clone();
        let find = async move |id: ClientId| {
            let found = spawn_blocking(move || book.token(&id)).await;
            found.unwrap_or_default()
        };
        let client = wire::admit(&mut stream, port, find).await?;
        Ok((stream, client))
    }

    async fn serve(&self, stream: TcpStream, client: ClientId, stop: CancellationToken) {
        let number = self.next_session.fetch_add(1, Ordering::Relaxed);
        {
            let mut sessions = lock(&self.sessions);
            if sessions.len() >= MOST_SESSIONS {
                log::warn!("assistant session limit reached");
                return;
            }
            sessions.insert(
                number,
                Connection {
                    client: client.clone(),
                    stop: stop.clone(),
                },
            );
        }
        let _ended = Ended(self, number);
        // Client may have been removed during the handshake before insertion above.
        if self.book.access(client.as_str()).is_none() {
            return;
        }
        let (read, write) = stream.into_split();
        let transport = AsyncRwTransport::new(read, write).with_max_line_length(MAX_LINE);
        let session = Session::new(self.book.clone(), client);
        // Only fails if the client disconnects or sends invalid data before its first request.
        if let Ok(running) = serve_server_with_ct(session, transport, stop).await {
            let _ = running.waiting().await;
        }
    }
}

/// Removes a session entry from the active map on drop.
struct Ended<'a>(&'a Shared, u64);

impl Drop for Ended<'_> {
    fn drop(&mut self) {
        lock(&self.0.sessions).remove(&self.1);
    }
}
