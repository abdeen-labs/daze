//! Simulated devices, each with this crate's client, around the real server in this process.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use daze_core::model::AlertSpec;
use daze_core::platform::MemorySecretStore;
use daze_server::push::{OutgoingPush, PushKind};
use daze_server::testing::{ManualClock, RecordingPusher, TestDatabase};
use daze_server::{App, Clock, Config, Rate, RateLimits, Sender, invites, router};
use daze_sync::kinds::SyncRecord;
use daze_sync::*;
use serde_json::Value;
use tower::ServiceExt;

pub const HOST: &str = "alerts.example.test";
pub const NOW: i64 = 1_805_029_200;
pub const WORK: &str = "google:me@example.test:work";

pub struct Server {
    pub router: Router,
    pub app: App,
    pub clock: Arc<ManualClock>,
    pub pusher: Arc<RecordingPusher>,
    pub db: TestDatabase,
}

impl Server {
    pub async fn start() -> Self {
        Self::start_at(HOST).await
    }

    pub async fn start_at(host: &str) -> Self {
        let rate = Rate {
            burst: 1_000_000,
            per_second: 1.0,
        };
        let mut config = Config::new(host);
        config.rate_limits = RateLimits {
            per_address: rate,
            per_device: rate,
            newcomers: rate,
            google: rate,
        };
        let db = TestDatabase::create().await;
        let clock = Arc::new(ManualClock::new(NOW));
        let pusher = Arc::new(RecordingPusher::default());
        let app = App::new(config, db.pool.clone(), pusher.clone(), clock.clone());
        Self {
            router: router(app.clone()),
            app,
            clock,
            pusher,
            db,
        }
    }

    pub fn now(&self) -> i64 {
        self.clock.now()
    }

    pub async fn invite(&self) -> String {
        invites::create(&self.db.pool, self.now()).await.unwrap()
    }

    /// What the server pushes now.
    pub async fn send_due(&self) -> Vec<OutgoingPush> {
        Sender::new(self.app.clone()).send_due().await.unwrap();
        self.pusher.take()
    }

    pub async fn count(&self, query: &'static str) -> i64 {
        sqlx::query_scalar(query)
            .fetch_one(&self.db.pool)
            .await
            .unwrap()
    }

    /// What Google sends when a calendar changed. Returns the status it gets.
    pub async fn google_notice(&self, channel: &str, token: &str) -> u16 {
        let request = Request::post("/v1/google/notifications")
            .header("X-Goog-Channel-ID", channel)
            .header("X-Goog-Channel-Token", token)
            .header("X-Goog-Resource-State", "exists")
            .header("X-Goog-Resource-ID", "resource")
            .header("X-Goog-Message-Number", "10")
            .body(Body::empty())
            .unwrap();
        let answer = self.router.clone().oneshot(request).await.unwrap();
        answer.status().as_u16()
    }

    pub fn device(&self, kind: ThisDevice) -> Device {
        Device::new(self, kind)
    }

    /// A new account with one Mac.
    pub async fn mac(&self) -> Device {
        self.mac_with_key().await.0
    }

    pub async fn mac_with_key(&self) -> (Device, String) {
        let mac = self.device(ThisDevice::Mac);
        let (key, text) = recovery_key(&mac);
        let invite = self.invite().await;
        mac.client
            .create_account(Some(&invite), "First Mac", &key)
            .await
            .unwrap();
        (mac, text)
    }

    pub async fn mac_and_phone(&self) -> (Device, Device) {
        let mac = self.mac().await;
        let phone = self.add_phone(&mac).await;
        (mac, phone)
    }

    pub async fn add_phone(&self, mac: &Device) -> Device {
        self.pair_phone(mac, "Phone").await
    }

    pub async fn pair_phone(&self, mac: &Device, name: &str) -> Device {
        let phone = self.device(ThisDevice::Iphone);
        let mut invite = mac.client.show_invite().await.unwrap();
        let code = invite.code().unwrap();
        let mut joining = phone.client.scan_invite(&code, name).unwrap();
        assert_eq!(
            phone.client.check_joining(&mut joining).await.unwrap(),
            JoinProgress::Waiting
        );
        mac.client.check_invite(&mut invite).await.unwrap();
        assert_eq!(
            phone.client.check_joining(&mut joining).await.unwrap(),
            JoinProgress::Joined
        );
        let token = [phone.client.device_id().unwrap().as_bytes().to_owned(); 2].concat();
        phone
            .client
            .set_push_token(&token, PushEnvironment::Production)
            .await
            .unwrap();
        phone
    }

    pub async fn add_mac(&self, phone: &Device, name: &str) -> Device {
        let mac = self.device(ThisDevice::Mac);
        let mut joining = mac.client.show_joining_code(name).await.unwrap();
        let code = joining.code().unwrap();
        let mut scanned = phone.client.scan_mac_code(&code).unwrap();
        phone.client.approve_mac(&mut scanned).await.unwrap();
        assert_eq!(
            mac.client.check_joining(&mut joining).await.unwrap(),
            JoinProgress::Joined
        );
        mac
    }
}

/// A recovery key that went through the confirmation, and its text.
pub fn recovery_key(device: &Device) -> (ConfirmedRecoveryKey, String) {
    let draft = device.client.draft_recovery_key();
    let text = draft.text().to_string();
    let groups: Vec<&str> = text.split('-').collect();
    let asked = draft.groups_to_confirm().map(|group| groups[group]);
    (draft.confirm(asked).unwrap(), text)
}

/// How a request goes wrong.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fault {
    /// It never arrives.
    Dropped,
    /// It is carried out, and the answer is lost.
    AnswerLost,
}

type Hook = Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>;

/// The way to the server, with accidents.
pub struct TestWire {
    router: Router,
    /// Everything is dropped.
    pub offline: AtomicBool,
    /// For requests to come, by method and the end of the path. Each is used once.
    faults: Mutex<Vec<(&'static str, String, Fault)>>,
    /// After this many more requests the line goes dead, the last one ending in the fault.
    cut_after: Mutex<Option<(usize, Fault)>>,
    /// What happens elsewhere right before a request arrives.
    before: Mutex<Vec<(&'static str, String, Hook)>>,
    pub log: Mutex<Vec<String>>,
}

impl TestWire {
    /// The next request that matches goes wrong.
    pub fn fault(&self, method: &'static str, path_end: &str, fault: Fault) {
        let mut faults = self.faults.lock().unwrap();
        faults.push((method, path_end.to_owned(), fault));
    }

    pub fn cut_after(&self, requests: usize, fault: Fault) {
        *self.cut_after.lock().unwrap() = Some((requests, fault));
        self.offline.store(false, Ordering::SeqCst);
    }

    pub fn repair(&self) {
        *self.cut_after.lock().unwrap() = None;
        self.offline.store(false, Ordering::SeqCst);
    }

    /// Runs `then` right before the next matching request arrives.
    pub fn before(
        &self,
        method: &'static str,
        path_end: &str,
        then: impl Future<Output = ()> + Send + 'static,
    ) {
        let hook: Hook = Box::new(move || Box::pin(then));
        self.before
            .lock()
            .unwrap()
            .push((method, path_end.to_owned(), hook));
    }

    pub fn requests(&self) -> usize {
        self.log.lock().unwrap().len()
    }

    fn next_fault(&self, method: &str, path: &str) -> Option<Fault> {
        if self.offline.load(Ordering::SeqCst) {
            return Some(Fault::Dropped);
        }
        if let Some((left, fault)) = &mut *self.cut_after.lock().unwrap() {
            *left -= 1;
            if *left == 0 {
                self.offline.store(true, Ordering::SeqCst);
                return Some(*fault);
            }
        }
        let mut faults = self.faults.lock().unwrap();
        let at = faults
            .iter()
            .position(|(of, end, _)| *of == method && path.ends_with(end.as_str()))?;
        Some(faults.remove(at).2)
    }
}

impl Wire for TestWire {
    fn send(&self, request: WireRequest) -> BoxFuture<'_, Result<WireAnswer, WireError>> {
        Box::pin(async move {
            let line = format!("{} {}", request.method, request.path);
            self.log.lock().unwrap().push(line);
            let hook = {
                let mut before = self.before.lock().unwrap();
                let at = before.iter().position(|(method, end, _)| {
                    *method == request.method && request.path.ends_with(end.as_str())
                });
                at.map(|at| before.remove(at).2)
            };
            if let Some(hook) = hook {
                hook().await;
            }
            let fault = self.next_fault(request.method, &request.path);
            if fault == Some(Fault::Dropped) {
                return Err(WireError::NotSent);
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
            if fault == Some(Fault::AnswerLost) {
                return Err(WireError::Lost);
            }
            Ok(WireAnswer { status, body })
        })
    }
}

/// A device: the client, what it stores, and an app of the simplest kind.
#[derive(Clone)]
pub struct Device {
    pub client: Arc<SyncClient>,
    pub kind: ThisDevice,
    pub secrets: Arc<MemorySecretStore>,
    pub data: Arc<AppData>,
    pub wire: Arc<TestWire>,
    clock: Arc<ManualClock>,
    /// How far this device's own clock is off.
    pub clock_error: Arc<AtomicI64>,
}

/// The app's database: what sync stores in it, and the app's own table of records.
#[derive(Default)]
pub struct AppData {
    pub state: MemoryStateStore,
    /// Every value that was ever stored in it.
    pub written: Mutex<Vec<u8>>,
    table: Mutex<BTreeMap<(u8, String), Value>>,
}

impl RecordSink for AppData {
    fn receive(&self) -> Result<()> {
        self.state.transaction(&mut |state| {
            records::receive(state, &merge_fields, &mut |change| {
                let mut table = self.table.lock().unwrap();
                let key = (change.kind.0, change.key.clone());
                match &change.body {
                    Some(body) => table.insert(key, body.clone()),
                    None => table.remove(&key),
                };
                Ok(())
            })
            .map(drop)
        })
    }
}

impl Device {
    fn new(server: &Server, kind: ThisDevice) -> Self {
        let wire = Arc::new(TestWire {
            router: server.router.clone(),
            offline: AtomicBool::new(false),
            faults: Mutex::default(),
            cut_after: Mutex::default(),
            before: Mutex::default(),
            log: Mutex::default(),
        });
        let (secrets, data, clock_error) = (Arc::default(), Arc::default(), Arc::default());
        Self {
            client: client(kind, &secrets, &data, &wire, &server.clock, &clock_error),
            kind,
            secrets,
            data,
            wire,
            clock: server.clock.clone(),
            clock_error,
        }
    }

    /// Starts the app again. Only what was stored is left.
    pub fn restart(&mut self) {
        self.client = client(
            self.kind,
            &self.secrets,
            &self.data,
            &self.wire,
            &self.clock,
            &self.clock_error,
        );
    }

    pub fn state<T>(&self, work: impl FnOnce(&dyn State) -> Result<T>) -> Result<T> {
        let (mut work, mut out) = (Some(work), None);
        self.data.state.transaction(&mut |state| {
            out = Some(work.take().unwrap()(state)?);
            Ok(())
        })?;
        Ok(out.unwrap())
    }

    /// The user changes something: the app stores it and queues it, in one transaction.
    pub fn save<T: SyncRecord>(&self, record: &T) {
        self.state(|state| records::put(state, record)).unwrap();
        let mut table = self.data.table.lock().unwrap();
        table.insert((T::KIND.0, record.key()), record.encode().unwrap());
    }

    pub fn delete<T: SyncRecord>(&self, key: &str) {
        self.state(|state| records::delete::<T>(state, key))
            .unwrap();
        let mut table = self.data.table.lock().unwrap();
        table.remove(&(T::KIND.0, key.to_owned()));
    }

    /// What the app shows, which must be what sync has.
    pub fn shown<T: SyncRecord>(&self, key: &str) -> Option<T> {
        let table = self.data.table.lock().unwrap();
        let body = table.get(&(T::KIND.0, key.to_owned()));
        body.map(|body| T::decode(body).unwrap())
    }

    /// The account key, for writing to the server what this crate never would.
    pub fn account_key(&self) -> daze_crypto::AccountKey {
        let account = self.account_item(0).try_into().unwrap();
        let generation = u32::from_be_bytes(self.account_item(1).try_into().unwrap());
        let account = daze_crypto::AccountId::from_bytes(account);
        daze_crypto::AccountKey::from_parts(account, generation, &self.account_item(2)).unwrap()
    }

    /// This device's own keys, for signing what this crate never would.
    pub fn device_keys(&self) -> daze_crypto::DeviceKeys {
        daze_crypto::DeviceKeys::from_bytes(&self.account_item(3)).unwrap()
    }

    /// The last device list it accepted.
    pub fn roster_pin(&self) -> daze_crypto::RosterPin {
        daze_crypto::RosterPin::from_bytes(&self.account_item(4)).unwrap()
    }

    fn account_item(&self, field: usize) -> Vec<u8> {
        use daze_core::platform::SecretStore;
        let item = self.secrets.get(custody::ACCOUNT_SECRET).unwrap().unwrap();
        let mut rest = &item[1..];
        for _ in 0..field {
            let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
            rest = &rest[4 + len..];
        }
        let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
        rest[4..4 + len].to_vec()
    }

    pub async fn sync(&self) -> SyncReport {
        let report = self.client.sync(&*self.data).await.unwrap();
        assert_eq!(report.incomplete, None);
        report
    }

    pub async fn publish(&self, plan: &TestPlan) -> Published {
        self.client.publish_alerts(WORK, plan).await.unwrap()
    }

    pub fn ids(&self) -> AlertIds {
        self.client.alert_ids().unwrap()
    }

    /// Whether this device would show the alert.
    pub fn handled(&self, id: AlertId, send_at: i64) -> Option<HandledAlert> {
        self.state(|state| handled::get(state, id, send_at))
            .unwrap()
    }
}

struct Recording<'a>(&'a dyn State, &'a Mutex<Vec<u8>>);

impl State for Recording<'_> {
    fn get(&self, space: &str, key: &str) -> Result<Option<Vec<u8>>> {
        self.0.get(space, key)
    }

    fn list(&self, space: &str) -> Result<Vec<(String, Vec<u8>)>> {
        self.0.list(space)
    }

    fn put(&self, space: &str, key: &str, value: &[u8]) -> Result<()> {
        let mut written = self.1.lock().unwrap();
        written.extend([key.as_bytes(), b" ", value, b"\n"].concat());
        self.0.put(space, key, value)
    }

    fn delete(&self, space: &str, key: &str) -> Result<()> {
        self.0.delete(space, key)
    }

    fn clear(&self) -> Result<()> {
        self.0.clear()
    }
}

fn client(
    kind: ThisDevice,
    secrets: &Arc<MemorySecretStore>,
    data: &Arc<AppData>,
    wire: &Arc<TestWire>,
    clock: &Arc<ManualClock>,
    clock_error: &Arc<AtomicI64>,
) -> Arc<SyncClient> {
    /// The state is one part of the app's data.
    struct Within(Arc<AppData>);
    impl StateStore for Within {
        fn transaction(&self, work: &mut dyn FnMut(&dyn State) -> Result<()>) -> Result<()> {
            self.0
                .state
                .transaction(&mut |state| work(&Recording(state, &self.0.written)))
        }
    }
    let (clock, clock_error) = (clock.clone(), clock_error.clone());
    let runtime = Runtime {
        clock: Arc::new(move || clock.now() + clock_error.load(Ordering::SeqCst)),
        pause: Arc::new(|_| Box::pin(async {})),
        ..Runtime::system()
    };
    Arc::new(SyncClient::new(
        &ServerAddress::new(HOST).unwrap(),
        kind,
        secrets.clone(),
        Arc::new(Within(data.clone())),
        wire.clone(),
        runtime,
    ))
}

/// The events of one calendar at Google, which every device sees alike.
#[derive(Clone, Default)]
pub struct TestPlan(pub Arc<Mutex<Vec<AlertToSend>>>);

impl TestPlan {
    pub fn of(alerts: &[AlertToSend]) -> Self {
        Self(Arc::new(Mutex::new(alerts.to_vec())))
    }

    pub fn add(&self, alert: AlertToSend) {
        self.0.lock().unwrap().push(alert);
    }

    pub fn remove(&self, uid: &str) {
        self.0.lock().unwrap().retain(|alert| alert.uid != uid);
    }
}

impl AlertPlanner for TestPlan {
    fn plan<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<AlertPlan>> {
        let alerts = self.0.lock().unwrap().clone();
        Box::pin(async move {
            Ok(AlertPlan {
                through: i64::MAX,
                alerts,
                only_own: false,
            })
        })
    }
}

/// An alert ten minutes before an event of half an hour.
pub fn alert(uid: &str, title: &str, send_at: i64) -> AlertToSend {
    let start = send_at + 600;
    AlertToSend {
        uid: uid.into(),
        occurrence: "20270314T130000Z".into(),
        spec: AlertSpec::Before { minutes: 10 },
        title: title.into(),
        location: Some("Room 4".into()),
        call: None,
        time: AlertTime::Timed {
            start,
            end: start + 1800,
        },
        send_at,
        ends_at: start + 1800,
    }
}

pub fn event(alert: &AlertToSend) -> AlertedEvent {
    AlertedEvent {
        calendar: WORK.into(),
        uid: alert.uid.clone(),
        occurrence: alert.occurrence.clone(),
        timing: AlertTiming::Planned(alert.spec),
    }
}

/// Those the user sees.
pub fn visible(mut pushes: Vec<OutgoingPush>) -> Vec<OutgoingPush> {
    pushes.retain(|push| push.kind == PushKind::Alert);
    pushes
}

/// What a notification extension makes of a push.
pub fn opened(device: &Device, push: &OutgoingPush) -> ReceivedAlert {
    open_alert(&*device.secrets, &push.payload, device.clock.now()).unwrap()
}

/// Every alert the server would still send, by opaque ID.
pub async fn alerts_on_server(server: &Server) -> Vec<(Vec<u8>, i64)> {
    sqlx::query_as("SELECT alert_id, send_at FROM alerts ORDER BY send_at, alert_id")
        .fetch_all(&server.db.pool)
        .await
        .unwrap()
}
