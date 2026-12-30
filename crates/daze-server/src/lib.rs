//! Alert server library shared by the server binary and in-process integration tests.
//!
//! `daze_proto` defines the wire contract. The server stores client-encrypted payloads,
//! serves incremental sync feeds, and delivers due alerts via APNs without holding any
//! decryption keys.
//!
//! ```no_run
//! # async fn example(pusher: std::sync::Arc<dyn daze_server::Pusher>) -> Result<(), Box<dyn std::error::Error>> {
//! use std::sync::Arc;
//! use daze_server::{App, Config, Sender, SystemClock, db};
//!
//! let pool = db::connect("postgres://…", 10).await?;
//! db::migrate(&pool).await?;
//! let app = App::new(Config::new("alerts.example.com"), pool, pusher, Arc::new(SystemClock));
//! let router = daze_server::router(app.clone());
//! let sender = Sender::new(app);
//! # Ok(()) }
//! ```
//!
//! Tests stub APNs via [`Pusher`] and time via [`Clock`]; the `testing` feature provides both
//! along with ephemeral test databases. Google notifications need no stub because the server
//! never makes outbound calls to Google—tests simply post directly to
//! `POST /v1/google/notifications`.

#![forbid(unsafe_code)]

use std::sync::Arc;

use sqlx::PgPool;

pub mod apns;
mod auth;
pub mod cleanup;
pub mod clock;
pub mod config;
pub mod db;
mod error;
pub mod invites;
mod limits;
pub mod logging;
pub mod push;
mod routes;
pub mod sender;
mod store;
#[cfg(feature = "testing")]
pub mod testing;

pub use clock::{Clock, SystemClock};
pub use config::Config;
pub use limits::{Rate, RateLimits};
pub use push::Pusher;
pub use routes::router;
pub use sender::Sender;

/// Everything the router and the sender share. Cloning is cheap.
#[derive(Clone)]
pub struct App(Arc<Inner>);

struct Inner {
    config: Config,
    pool: PgPool,
    pusher: Arc<dyn Pusher>,
    clock: Arc<dyn Clock>,
    limiter: limits::Limiter,
}

impl App {
    /// `pool` must be connected to a database that [`db::migrate`] has been run on.
    pub fn new(
        config: Config,
        pool: PgPool,
        pusher: Arc<dyn Pusher>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self(Arc::new(Inner {
            limiter: limits::Limiter::new(&config.rate_limits),
            config,
            pool,
            pusher,
            clock,
        }))
    }

    pub fn pool(&self) -> &PgPool {
        &self.0.pool
    }

    pub(crate) fn config(&self) -> &Config {
        &self.0.config
    }

    pub(crate) fn pusher(&self) -> &dyn Pusher {
        &*self.0.pusher
    }

    pub(crate) fn limiter(&self) -> &limits::Limiter {
        &self.0.limiter
    }

    pub(crate) fn now(&self) -> i64 {
        self.0.clock.now()
    }
}
