use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use daze_app::{App, Attention, SyncListener, SyncParts, SyncStatus};
use daze_core::engine::AlertItem;
use daze_core::google::http::Endpoints;
use daze_core::store::Store;
use daze_server::push::{OutgoingPush, PushKind};
use daze_server::testing::{ManualClock, RecordingPusher, TestDatabase};
use daze_server::{App as ServerApp, Clock, Config, Rate, RateLimits, Sender, invites, router};
use daze_sync::*;
use jiff::Timestamp;
use tower::ServiceExt;

use crate::engine_support::{Bench, at};

pub const HOST: &str = "alerts.example.test";

pub struct Server {
    pub router: Router,
    pub app: ServerApp,
    pub clock: Arc<ManualClock>,
    pub pusher: Arc<RecordingPusher>,
    pub db: TestDatabase,
}

impl Server {
    /// Its clock starts when that of a [`Bench`] does.
    pub async fn start() -> Self {
        let rate = Rate {
            burst: 1_000_000,
            per_second: 1.0,
        };
        let mut config = Config::new(HOST);
        config.rate_limits = RateLimits {
            per_address: rate,
            per_device: rate,
            newcomers: rate,
            google: rate,
        };
        let db = TestDatabase::create().await;
        let clock = Arc::new(ManualClock::new(at("2027-01-01T12:00:00Z").as_second()));
        let pusher = Arc::new(RecordingPusher::default());
        let app = ServerApp::new(config, db.pool.clone(), pusher.clone(), clock.clone());
        Self {
            router: router(app.clone()),
            app,
            clock,
            pusher,
            db,
        }
    }

    pub async fn invite(&self) -> String {
        let now = self.clock.now();
        invites::create(&self.db.pool, now).await.unwrap()
    }

    /// The alerts that the server pushes now.
    pub async fn alerts_due(&self) -> Vec<OutgoingPush> {
        let mut pushes = self.pushes_due().await;
        pushes.retain(|push| push.kind == PushKind::Alert);
        pushes
    }

    pub async fn pushes_due(&self) -> Vec<OutgoingPush> {
        Sender::new(self.app.clone()).send_due().await.unwrap();
        self.pusher.take()
    }

    /// When every alert that the server has is due, soonest first.
    pub async fn schedule(&self) -> Vec<Timestamp> {
        let times: Vec<i64> = sqlx::query_scalar("SELECT send_at FROM alerts ORDER BY send_at")
            .fetch_all(&self.db.pool)
            .await
            .unwrap();
        let time = |seconds| Timestamp::from_second(seconds).unwrap();
        times.into_iter().map(time).collect()
    }

    /// Writes something else over the signed device list, as any device in the account could.
    /// Returns what was there.
    pub async fn replace_list(&self, sealed: Vec<u8>, version: i64) -> (Vec<u8>, i64) {
        let list = "record_id IN (SELECT roster_id FROM accounts)";
        let before = format!("SELECT sealed, version FROM records WHERE {list}");
        let before = sqlx::query_as(sqlx::AssertSqlSafe(before))
            .fetch_one(&self.db.pool)
            .await
            .unwrap();
        let change = format!("UPDATE records SET sealed = $1, version = $2 WHERE {list}");
        sqlx::query(sqlx::AssertSqlSafe(change))
            .bind(sealed)
            .bind(version)
            .execute(&self.db.pool)
            .await
            .unwrap();
        before
    }

    pub fn mac(&self) -> Device {
        self.device(ThisDevice::Mac, Bench::new())
    }

    pub fn phone(&self) -> Device {
        self.device(ThisDevice::Iphone, Bench::new())
    }

    pub fn device(&self, kind: ThisDevice, bench: Bench) -> Device {
        Device::new(self, kind, bench, false)
    }

    /// A Mac with an account of its own.
    pub async fn mac_with_account(&self) -> Device {
        let mac = self.mac();
        mac.create_account(self).await;
        mac
    }

    pub async fn mac_and_phone(&self) -> (Device, Device) {
        let mac = self.mac_with_account().await;
        let phone = self.phone();
        phone.join(&mac).await;
        (mac, phone)
    }
}

pub struct TestWire {
    router: Router,
    pub offline: AtomicBool,
    /// After the next request for this path the line goes dead.
    pub last_path: Mutex<Option<&'static str>>,
    pub requests: Mutex<Vec<String>>,
}

impl Wire for TestWire {
    fn send(&self, request: WireRequest) -> BoxFuture<'_, Result<WireAnswer, WireError>> {
        Box::pin(async move {
            let line = format!("{} {}", request.method, request.path);
            self.requests.lock().unwrap().push(line);
            if self.offline.load(Ordering::SeqCst) {
                return Err(WireError::NotSent);
            }
            let is_last = *self.last_path.lock().unwrap() == Some(request.path.as_str());
            if is_last {
                self.offline.store(true, Ordering::SeqCst);
            }
            let mut builder = Request::builder().method(request.method).uri(request.path);
            for (name, value) in request.headers {
                builder = builder.header(name, value);
            }
            let sent = builder.body(Body::from(request.body)).unwrap();
            let answer = self.router.clone().oneshot(sent).await.unwrap();
            let status = answer.status().as_u16();
            let body = axum::body::to_bytes(answer.into_body(), usize::MAX);
            let body = body.await.unwrap().to_vec();
            Ok(WireAnswer { status, body })
        })
    }
}

/// What the app was told about sync.
#[derive(Default)]
pub struct Heard {
    pub dismissed: Mutex<Vec<String>>,
}

impl SyncListener for Heard {
    fn sync_changed(&self, _: SyncStatus) {}

    fn alerts_dismissed(&self, notification_ids: Vec<String>) {
        self.dismissed.lock().unwrap().extend(notification_ids);
    }
}

pub struct Device {
    pub app: App,
    pub bench: Bench,
    pub wire: Arc<TestWire>,
    pub heard: Arc<Heard>,
    pub kind: ThisDevice,
    server_clock: Arc<ManualClock>,
}

impl std::ops::Deref for Device {
    type Target = Bench;

    fn deref(&self) -> &Bench {
        &self.bench
    }
}

impl Device {
    pub fn new(server: &Server, kind: ThisDevice, bench: Bench, in_background: bool) -> Self {
        let wire = Arc::new(TestWire {
            router: server.router.clone(),
            offline: AtomicBool::new(false),
            last_path: Mutex::default(),
            requests: Mutex::default(),
        });
        let now = bench.now.clone();
        let parts = SyncParts {
            address: ServerAddress::new(HOST).unwrap(),
            device: kind,
            secrets: bench.secrets.clone(),
            wire: wire.clone(),
            runtime: Runtime {
                clock: Arc::new(move || now.lock().unwrap().as_second()),
                pause: Arc::new(|_| Box::pin(async {})),
                ..Runtime::system()
            },
            in_background,
        };
        let app = App::with_parts(bench.engine.clone(), Some(parts)).unwrap();
        let heard = Arc::new(Heard::default());
        app.set_sync_listener(Some(heard.clone()));
        Self {
            app,
            bench,
            wire,
            heard,
            kind,
            server_clock: server.clock.clone(),
        }
    }

    pub async fn create_account(&self, server: &Server) {
        let invite = server.invite().await;
        let key = self.recovery_key();
        self.app
            .create_account(Some(invite), "Mac".into(), key)
            .await
            .unwrap();
        self.sync().await;
    }

    /// Pairs this device with `member`, which has to be of the other kind, and syncs both.
    pub async fn join(&self, member: &Device) {
        if self.kind == ThisDevice::Iphone {
            let invite = member.app.show_invite().await.unwrap();
            let code = invite.code().unwrap();
            let invite = Arc::new(tokio::sync::Mutex::new(invite));
            let joining = self.app.scan_invite(&code, "Phone").unwrap();
            let joining = Arc::new(tokio::sync::Mutex::new(joining));
            self.app.check_joining(joining.clone()).await.unwrap();
            member.app.check_invite(invite).await.unwrap();
            let progress = self.app.check_joining(joining).await.unwrap();
            assert_eq!(progress, JoinProgress::Joined);
        } else {
            let joining = self
                .app
                .show_joining_code("Second Mac".into())
                .await
                .unwrap();
            let code = joining.code().unwrap();
            let joining = Arc::new(tokio::sync::Mutex::new(joining));
            let scanned = member.app.scan_mac_code(&code).unwrap();
            let scanned = Arc::new(tokio::sync::Mutex::new(scanned));
            member.app.approve_mac(scanned).await.unwrap();
            let progress = self.app.check_joining(joining).await.unwrap();
            assert_eq!(progress, JoinProgress::Joined);
        }
        self.sync().await;
        member.sync().await;
        self.sync().await;
        let token = vec![self.wire.requests.lock().unwrap().len() as u8; 32];
        self.app
            .set_push_token(token, PushEnvironment::Production)
            .await
            .unwrap();
    }

    /// The same device after the app was opened again.
    pub fn reopened(&self, server: &Server) -> Device {
        let bench = Bench {
            engine: self.engine.clone(),
            secrets: self.secrets.clone(),
            fetcher: self.fetcher.clone(),
            now: self.now.clone(),
        };
        Device::new(server, self.kind, bench, false)
    }

    pub fn recovery_key(&self) -> Arc<ConfirmedRecoveryKey> {
        let draft = self.app.draft_recovery_key().unwrap();
        let text = draft.text().to_string();
        let groups: Vec<&str> = text.split('-').collect();
        let asked = draft.groups_to_confirm().map(|group| groups[group]);
        Arc::new(draft.confirm(asked).unwrap())
    }

    /// The user says that they recognize every device in the list.
    pub async fn confirm_devices(&self) {
        let list = self.app.devices().await.unwrap();
        self.app.mark_reviewed(list).await.unwrap();
    }

    pub async fn sync(&self) {
        self.app.sync_now().await.unwrap();
    }

    pub fn go_offline(&self, offline: bool) {
        self.wire.offline.store(offline, Ordering::SeqCst);
    }

    /// Lets time pass for this device and the server.
    pub fn wait_until(&self, text: &str) {
        self.bench.set_now(text);
        self.server_clock.set(at(text).as_second());
    }

    /// The alerts to show from now until `to`.
    pub fn due(&self, to: &str) -> Vec<AlertItem> {
        let now = *self.bench.now.lock().unwrap();
        self.app.pending_alerts(now, at(to), 100).unwrap()
    }

    pub fn attention(&self) -> Vec<Attention> {
        self.app.sync_status().attention
    }

    /// The title that a notification shows after its extension has worked on it.
    pub fn title_of(&self, push: &OutgoingPush) -> String {
        self.content_of(push).title
    }

    /// The call link that the extension finds in a notification.
    pub fn call_of(&self, push: &OutgoingPush) -> Option<String> {
        self.content_of(push).call
    }

    fn content_of(&self, push: &OutgoingPush) -> AlertContent {
        let now = self.bench.now.lock().unwrap().as_second();
        let alert = daze_app::open_alert(&*self.bench.secrets, &push.payload, now);
        alert.unwrap().content
    }
}

pub fn on_disk(path: &std::path::Path, google: Endpoints) -> Bench {
    Bench::with_google(Store::open(path).unwrap(), Arc::default(), google)
}
