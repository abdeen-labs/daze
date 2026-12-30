//! What tests put in the place of Apple, the clock and a deployed database.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, PoisonError};

use daze_proto::{Push, UnixSeconds};
use sqlx::PgPool;

use crate::clock::Clock;
use crate::db;
use crate::push::{OutgoingPush, PushError, PushFuture, Pusher};

/// A clock that moves only when told to.
pub struct ManualClock(AtomicI64);

impl ManualClock {
    pub fn new(now: UnixSeconds) -> Self {
        Self(AtomicI64::new(now))
    }

    pub fn set(&self, now: UnixSeconds) {
        self.0.store(now, Ordering::SeqCst);
    }

    pub fn advance(&self, seconds: i64) {
        self.0.fetch_add(seconds, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> UnixSeconds {
        self.0.load(Ordering::SeqCst)
    }
}

/// Records every push instead of sending it. Accepts all, unless told what to answer.
#[derive(Default)]
pub struct RecordingPusher {
    pushes: Mutex<Vec<OutgoingPush>>,
    answers: Mutex<VecDeque<Result<(), PushError>>>,
}

impl RecordingPusher {
    /// The answer to the next push that has none yet.
    pub fn answer_next(&self, answer: Result<(), PushError>) {
        self.answers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(answer);
    }

    /// Every push since the last call, whatever the answer to it was.
    pub fn take(&self) -> Vec<OutgoingPush> {
        std::mem::take(&mut self.pushes.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Pusher for RecordingPusher {
    fn push(&self, push: OutgoingPush) -> PushFuture<'_> {
        self.pushes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(push);
        let answer = self
            .answers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front();
        Box::pin(async move { answer.unwrap_or(Ok(())) })
    }
}

impl OutgoingPush {
    /// The payload as the device parses it.
    pub fn parsed(&self) -> Push {
        serde_json::from_slice(&self.payload).expect("the server sends valid pushes")
    }
}

/// A database of its own for one test, on the server that `DATABASE_URL` names, with the schema
/// in place. It is dropped with this value.
pub struct TestDatabase {
    admin_url: String,
    pub name: String,
    pub pool: PgPool,
}

impl TestDatabase {
    /// Panics if `DATABASE_URL` isn't set. A test that quietly did nothing would look the same
    /// as one that passed.
    pub async fn create() -> Self {
        let database = Self::create_empty().await;
        db::migrate(&database.pool).await.expect("the schema");
        database
    }

    /// Without the schema.
    pub async fn create_empty() -> Self {
        let admin_url = std::env::var("DATABASE_URL").expect(
            "DATABASE_URL must name a Postgres server for tests; scripts/test-server.sh runs one",
        );
        let name = format!("daze_test_{}", uuid::Uuid::new_v4().simple());
        let admin = db::connect(&admin_url, 1).await.expect("a connection");
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}")))
            .execute(&admin)
            .await
            .expect("a new database");
        admin.close().await;
        let pool = db::connect(&with_database(&admin_url, &name), 8)
            .await
            .expect("a connection");
        Self {
            admin_url,
            name,
            pool,
        }
    }

    /// Another pool, as a second instance of the server would have.
    pub async fn second_pool(&self) -> PgPool {
        db::connect(&with_database(&self.admin_url, &self.name), 8)
            .await
            .expect("a connection")
    }
}

/// The same URL for another database.
fn with_database(url: &str, name: &str) -> String {
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let authority = base.find("://").map_or(0, |at| at + 3);
    let end = base[authority..]
        .find('/')
        .map_or(base.len(), |at| authority + at);
    let query = if query.is_empty() {
        String::new()
    } else {
        format!("?{query}")
    };
    format!("{}/{name}{query}", &base[..end])
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        let (url, name) = (self.admin_url.clone(), self.name.clone());
        // The test's own runtime may be shutting down, and can't be waited on from here.
        let dropped = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            runtime.block_on(async {
                let admin = db::connect(&url, 1).await?;
                let statement = format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)");
                sqlx::raw_sql(sqlx::AssertSqlSafe(statement))
                    .execute(&admin)
                    .await?;
                admin.close().await;
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
            })
        })
        .join();
        if !matches!(dropped, Ok(Ok(()))) {
            eprintln!("the test database {} was left behind", self.name);
        }
    }
}
