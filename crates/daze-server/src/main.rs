//! The server, and the command that makes invite codes.

use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use daze_server::apns::ApnsClient;
use daze_server::config::{Environment, database_url};
use daze_server::{App, Clock, Sender, SystemClock, db, invites, logging, push, router};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio_util::sync::CancellationToken;

type AnyError = Box<dyn std::error::Error + Send + Sync>;

const USAGE: &str = "usage: daze-server [serve | create-invite]";

/// How long requests and pushes under way may take after a signal to stop. Less than the 30
/// seconds that `docs/server.md` has Railway wait before it kills the process.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(25);

const DATABASE_CONNECTIONS: u32 = 10;

#[tokio::main]
async fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let result = match arguments.as_slice() {
        [] | ["serve"] => {
            let level = std::env::var("RUST_LOG").unwrap_or_default();
            tracing_subscriber::fmt()
                .json()
                .flatten_event(true)
                .with_env_filter(logging::filter(&level))
                .init();
            serve().await
        }
        ["create-invite"] => create_invite().await,
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // Display only; see `daze_server::logging`.
            eprintln!("daze-server: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn create_invite() -> Result<(), AnyError> {
    let pool = db::connect(&database_url()?, 1).await?;
    db::migrate(&pool).await?;
    println!("{}", invites::create(&pool, SystemClock.now()).await?);
    Ok(())
}

/// Stands in for Apple when pushes are turned off. The sender doesn't run then.
struct NoPushes;

impl daze_server::Pusher for NoPushes {
    fn push(&self, _: push::OutgoingPush) -> push::PushFuture<'_> {
        Box::pin(async {
            Err(push::PushError::Misconfigured {
                reason: push::Reason::new("PushesAreOff"),
            })
        })
    }
}

async fn serve() -> Result<(), AnyError> {
    let environment = Environment::read()?;
    let clock = Arc::new(SystemClock);
    let pushes = environment.apns.is_some();
    let pusher: Arc<dyn daze_server::Pusher> = match environment.apns {
        Some(config) => Arc::new(ApnsClient::new(config, clock.clone())?),
        None => Arc::new(NoPushes),
    };
    let pool = db::connect(&environment.database_url, DATABASE_CONNECTIONS).await?;
    db::migrate(&pool).await?;
    let app = App::new(environment.app, pool.clone(), pusher, clock);

    let stop = stop_on_signal()?;
    let listener = TcpListener::bind(environment.listen).await?;
    tracing::info!(address = %environment.listen, pushes, "the server is running");
    let service = router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let mut server = tokio::spawn(
        axum::serve(listener, service)
            .with_graceful_shutdown(stop.clone().cancelled_owned())
            .into_future(),
    );
    let sender_stop = stop.clone();
    let mut sender = tokio::spawn(async move {
        if pushes {
            Sender::new(app).run(sender_stop).await;
        } else {
            tracing::warn!("pushes are off: no alert will be sent");
            sender_stop.cancelled().await;
        }
    });

    // Neither ends by itself. If one does, the process must go down with it and be restarted,
    // not carry on as a server that sends no alerts.
    tokio::select! {
        // First, because both also end when told to stop, which is no failure.
        biased;
        () = stop.cancelled() => {}
        ended = &mut server => {
            ended??;
            return Err("the HTTP server ended".into());
        }
        ended = &mut sender => {
            ended?;
            return Err("the sender ended".into());
        }
    }
    tracing::info!("stopping");
    let both = async { tokio::join!(server, sender) };
    match tokio::time::timeout(SHUTDOWN_TIMEOUT, both).await {
        Ok((server, sender)) => {
            server??;
            sender?;
        }
        Err(_) => tracing::warn!("stopped before everything was finished"),
    }
    pool.close().await;
    Ok(())
}

fn stop_on_signal() -> Result<CancellationToken, std::io::Error> {
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let stop = CancellationToken::new();
    let token = stop.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
        token.cancel();
    });
    Ok(stop)
}
