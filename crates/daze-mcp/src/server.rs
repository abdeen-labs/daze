//! Listens on the loopback interface and runs a session for each client that gets in.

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

/// Connections that haven't proved themselves yet. More are closed at once.
const MOST_GREETINGS: usize = 8;
/// How long a failed attempt keeps its place, which limits how fast anyone can try again.
const FAILED_PAUSE: Duration = Duration::from_secs(1);
/// A client starts one helper for each of its windows, so one can have several.
const MOST_SESSIONS: usize = 32;
/// The longest message a client may send, in bytes. A longer one is refused, not stored.
const MAX_LINE: usize = 256 * 1024;
const CLOSING_TIME: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Off,
    Listening,
    /// Another program uses the port, or another copy of Daze.
    PortTaken,
    /// The system refused to listen for another reason.
    Failed,
}

/// Everything the settings page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overview {
    /// What the user chose. The status says how it went.
    pub enabled: bool,
    pub status: Status,
    pub port: u16,
    pub clients: Vec<Client>,
    /// The IDs of the clients that are connected now.
    pub connected: Vec<String>,
    /// The user hid these.
    pub hidden_calendars: Vec<CalendarId>,
    /// Also hidden, until [`Assistants::set_calendar_hidden`] says one way or the other. A
    /// hidden iCloud calendar is missing, and each of these may be it under a new ID.
    pub undecided_calendars: Vec<CalendarId>,
    /// The IDs of the reminder lists that assistants may see, as long as Daze shows them too.
    pub shared_reminder_lists: Vec<String>,
    /// Latest first.
    pub activity: Vec<Activity>,
}

/// The server and its settings. Listening ends when this is dropped.
pub struct Assistants {
    shared: Arc<Shared>,
    /// Also keeps two changes of the switch or the port from running into each other.
    listener: Mutex<Listener>,
}

struct Listener {
    status: Status,
    running: Option<Running>,
}

struct Running {
    /// Ends the listener and all its sessions.
    stop: CancellationToken,
    /// Hangs up once the port is free again.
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
    /// Reads the settings. Nothing listens until [`Assistants::start`].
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

    /// The port that a client's configuration has to name.
    pub fn port(&self) -> u16 {
        self.shared.book.settings().port
    }

    /// Listens if the user turned this on and it isn't listening yet. Call it at launch, and to
    /// try again after the port was taken. How it went is in [`Overview::status`].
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

    /// Ends every connection, because each was made to the old port.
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

    /// Returns the client and its token, which can't be read again later.
    pub fn add_client(&self, name: &str, access: Access) -> Result<(Client, String)> {
        let (client, token) = self.shared.book.add_client(name, access)?;
        Ok((client, token.text()))
    }

    /// Applies to the next thing the client asks for, also over a connection it has.
    pub fn set_access(&self, id: &str, access: Access) -> Result<()> {
        self.shared.book.change(|settings| {
            let client = settings.clients.iter_mut().find(|client| client.id == id);
            client.ok_or(Error::UnknownClient)?.access = access;
            Ok(())
        })
    }

    /// Revokes the client's token and ends its connections.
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

    /// Applies to the next call. An assistant sees which tools there are when it connects.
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
                log::warn!("couldn't listen for assistants: {}", error.kind());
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
    /// Waits until the port is free, so that it can be taken again right after this.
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

/// Only the loopback address: nothing outside this Mac can connect.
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
            // Out of file descriptors, most likely. Asking again at once would spin.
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
                    log::warn!("a connection for assistants was refused: {error}");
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
    /// The connection is closed when this fails.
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
                log::warn!("too many assistants are connected");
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
        // It may have been removed while it proved itself, before it was in the list above.
        if self.book.access(client.as_str()).is_none() {
            return;
        }
        let (read, write) = stream.into_split();
        let transport = AsyncRwTransport::new(read, write).with_max_line_length(MAX_LINE);
        let session = Session::new(self.book.clone(), client);
        // Fails only if the client leaves, or says something else, before its first request.
        if let Ok(running) = serve_server_with_ct(session, transport, stop).await {
            let _ = running.waiting().await;
        }
    }
}

/// Takes a session off the list however it ends.
struct Ended<'a>(&'a Shared, u64);

impl Drop for Ended<'_> {
    fn drop(&mut self) {
        lock(&self.0.sessions).remove(&self.1);
    }
}
