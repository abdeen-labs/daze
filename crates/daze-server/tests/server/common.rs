//! Drives the server the way devices do: real keys, real signatures, real encryption.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use daze_crypto::pairing::{JoiningIphone, NewIphoneInvite, NewMac, PairingGrant, ScannedMac};
use daze_crypto::{
    AccountKey, AlertPayload, AlertTiming, Confirmed, DeviceKeys as Keys, EventRef, EventTime,
    RecordContent, RecordKind, RecoveryKey, RequestToSign, RosterPin, Rotation, SealedAccountKey,
    VerifiedRoster, os_random,
};
use daze_proto::*;
use daze_server::testing::{ManualClock, RecordingPusher, TestDatabase};
use daze_server::{App, Config, Rate, RateLimits, Sender, invites, router};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tower::ServiceExt;

pub const HOST: &str = "alerts.example.test";
pub const NOW: i64 = 1_805_029_200;

pub struct Server {
    pub router: Router,
    pub app: App,
    pub clock: Arc<ManualClock>,
    pub pusher: Arc<RecordingPusher>,
    pub db: TestDatabase,
}

/// Limits that no test reaches by accident.
pub fn roomy() -> RateLimits {
    let rate = Rate {
        burst: 1_000_000,
        per_second: 1.0,
    };
    RateLimits {
        per_address: rate,
        per_device: rate,
        newcomers: rate,
        google: rate,
    }
}

impl Server {
    pub async fn start() -> Self {
        Self::start_with(|_| {}).await
    }

    pub async fn start_with(change: impl FnOnce(&mut Config)) -> Self {
        let mut config = Config::new(HOST);
        config.rate_limits = roomy();
        change(&mut config);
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
        daze_server::Clock::now(&*self.clock)
    }

    pub async fn invite(&self) -> String {
        invites::create(&self.db.pool, self.now()).await.unwrap()
    }

    pub fn device(&self, platform: Platform) -> Client {
        Client {
            router: self.router.clone(),
            clock: self.clock.clone(),
            keys: Arc::new(Keys::generate(&mut os_random())),
            platform,
        }
    }

    pub fn sender(&self) -> Sender {
        Sender::new(self.app.clone())
    }

    pub async fn send_due(&self) -> Vec<daze_server::push::OutgoingPush> {
        self.sender().send_due().await.unwrap();
        self.pusher.take()
    }

    pub async fn count(&self, query: &'static str) -> i64 {
        sqlx::query_scalar(query)
            .fetch_one(&self.db.pool)
            .await
            .unwrap()
    }

    /// An account with one Mac.
    pub async fn account(&self) -> Account {
        let mac = self.device(Platform::Macos);
        let new = NewAccount::make(&mac, Some(self.invite().await));
        mac.post("/v1/accounts", &new.request).await.done();
        Account {
            key: new.key,
            roster: new.roster,
            roster_version: 1,
            recovery: new.recovery,
            mac,
            codes: Vec::new(),
        }
    }

    /// An account with a Mac and an iPhone that can be pushed to.
    pub async fn account_with_phone(&self) -> (Account, Client) {
        let mut account = self.account().await;
        let phone = account.add_phone(self).await;
        phone.register_push(&token(&phone)).await;
        (account, phone)
    }

    pub async fn google(&self, headers: &[(&str, &str)]) -> StatusCode {
        let mut request = Request::post("/v1/google/notifications");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request.body(Body::empty()).unwrap();
        self.router.clone().oneshot(request).await.unwrap().status()
    }
}

/// A push token of its own for each device.
pub fn token(device: &Client) -> String {
    format!("{0}{0}", device.id())
}

#[derive(Clone)]
pub struct Client {
    pub router: Router,
    pub clock: Arc<ManualClock>,
    pub keys: Arc<Keys>,
    pub platform: Platform,
}

/// A request before it is signed, so that a test can change any part of it.
pub struct Draft {
    pub host: String,
    pub method: String,
    pub path: String,
    pub timestamp: i64,
    pub nonce: [u8; 16],
    pub body: Vec<u8>,
}

impl Draft {
    pub fn sign(&self, keys: &Keys) -> Request<Body> {
        let signature = self.to_sign(keys).sign(keys);
        self.with_signature(keys, signature)
    }

    pub fn to_sign(&self, keys: &Keys) -> RequestToSign<'_> {
        RequestToSign {
            host: &self.host,
            method: &self.method,
            path_and_query: &self.path,
            device_id: keys.id(),
            timestamp: self.timestamp,
            nonce: self.nonce,
            body: &self.body,
        }
    }

    pub fn with_signature(&self, keys: &Keys, signature: [u8; 64]) -> Request<Body> {
        let signature = serde_json::to_value(Bytes(signature)).unwrap();
        Request::builder()
            .method(self.method.as_str())
            .uri(&self.path)
            .header(headers::DEVICE, keys.id().to_string())
            .header(headers::TIMESTAMP, self.timestamp)
            .header(headers::NONCE, RotationId(self.nonce).to_string())
            .header(headers::SIGNATURE, signature.as_str().unwrap())
            .body(Body::from(self.body.clone()))
            .unwrap()
    }
}

impl Client {
    pub fn id(&self) -> DeviceId {
        DeviceId(*self.keys.id().as_bytes())
    }

    pub fn proto_keys(&self) -> DeviceKeys {
        to_proto_keys(self.keys.public())
    }

    pub fn as_new(&self) -> NewDevice {
        NewDevice {
            keys: self.proto_keys(),
            platform: self.platform,
        }
    }

    pub fn draft(&self, method: &str, path: &str, body: Vec<u8>) -> Draft {
        Draft {
            host: HOST.into(),
            method: method.into(),
            path: path.into(),
            timestamp: daze_server::Clock::now(&*self.clock),
            nonce: RequestToSign::random_nonce(&mut os_random()),
            body,
        }
    }

    pub async fn send_raw(&self, request: Request<Body>) -> Reply {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        Reply {
            status,
            body: body.to_vec(),
        }
    }

    pub async fn send(&self, method: &str, path: &str, body: Vec<u8>) -> Reply {
        self.send_raw(self.draft(method, path, body).sign(&self.keys))
            .await
    }

    pub async fn get(&self, path: &str) -> Reply {
        self.send("GET", path, Vec::new()).await
    }

    pub async fn delete(&self, path: &str) -> Reply {
        self.send("DELETE", path, Vec::new()).await
    }

    pub async fn post(&self, path: &str, body: &impl Serialize) -> Reply {
        self.send("POST", path, serde_json::to_vec(body).unwrap())
            .await
    }

    pub async fn put(&self, path: &str, body: &impl Serialize) -> Reply {
        self.send("PUT", path, serde_json::to_vec(body).unwrap())
            .await
    }

    pub async fn register_push(&self, token: &str) {
        let registration = PushRegistration {
            token: Sensitive(token.into()),
            environment: PushEnvironment::Production,
        };
        self.put("/v1/devices/me/push-token", &registration)
            .await
            .done();
    }

    pub async fn changes(&self, since: u64, generation: u32) -> ChangesResponse {
        self.get(&format!(
            "/v1/changes?since={since}&generation={generation}"
        ))
        .await
        .ok()
    }

    pub async fn publish(
        &self,
        calendar: CalendarId,
        generation: u32,
        base_revision: u64,
        change: AlertSetChange,
    ) -> Reply {
        let request = PublishAlertsRequest {
            generation,
            base_revision,
            change,
        };
        self.post(&format!("/v1/alert-sets/{calendar}"), &request)
            .await
    }

    pub async fn dismiss(&self, alert_id: AlertId, send_at: i64) -> Reply {
        let dismissals = vec![Dismissal { alert_id, send_at }];
        self.post("/v1/dismissals", &DismissRequest { dismissals })
            .await
    }
}

#[derive(Debug)]
pub struct Reply {
    pub status: StatusCode,
    pub body: Vec<u8>,
}

impl Reply {
    #[track_caller]
    pub fn done(self) {
        let text = String::from_utf8_lossy(&self.body);
        assert_eq!(self.status, StatusCode::NO_CONTENT, "{text}");
        assert!(self.body.is_empty());
    }

    #[track_caller]
    pub fn ok<T: DeserializeOwned>(self) -> T {
        let text = String::from_utf8_lossy(&self.body);
        assert_eq!(self.status, StatusCode::OK, "{text}");
        serde_json::from_slice(&self.body).unwrap()
    }

    #[track_caller]
    pub fn error(self, code: ErrorCode) -> ErrorBody {
        let text = String::from_utf8_lossy(&self.body);
        let response: ErrorResponse = serde_json::from_slice(&self.body)
            .unwrap_or_else(|_| panic!("not an error but {}: {text}", self.status));
        assert_eq!(response.error.code, code, "{text}");
        assert_eq!(self.status.as_u16(), code.status());
        response.error
    }
}

pub fn to_proto_keys(keys: &daze_crypto::DevicePublicKeys) -> DeviceKeys {
    DeviceKeys {
        signing: Bytes(*keys.signing()),
        sealing: Bytes(*keys.sealing()),
    }
}

pub fn from_proto_keys(keys: &DeviceKeys) -> daze_crypto::DevicePublicKeys {
    daze_crypto::DevicePublicKeys::new(keys.signing.0, keys.sealing.0).unwrap()
}

pub fn wire<const N: usize>(bytes: Vec<u8>) -> Bytes<N> {
    Bytes(bytes.try_into().unwrap())
}

pub struct NewAccount {
    pub request: CreateAccountRequest,
    pub key: AccountKey,
    pub roster: VerifiedRoster,
    pub recovery: RecoveryKey,
}

impl NewAccount {
    pub fn make(device: &Client, invite: Option<String>) -> Self {
        let mut rng = os_random();
        let id = daze_crypto::AccountId::random(&mut rng);
        let key = AccountKey::generate(id, &mut rng);
        let recovery = RecoveryKey::generate(&mut rng);
        let roster = VerifiedRoster::create(id, &device.keys, recovery.recipient(), NOW);
        let request = CreateAccountRequest {
            account_id: AccountId(*id.as_bytes()),
            invite_code: invite.map(Sensitive),
            device: device.as_new(),
            recovery: recovery_setup(&key, &roster),
            roster: seal_roster(&key, &roster, 0),
        };
        Self {
            request,
            key,
            roster,
            recovery,
        }
    }
}

pub fn recovery_setup(key: &AccountKey, roster: &VerifiedRoster) -> RecoverySetup {
    RecoverySetup {
        login_key: Bytes(*roster.recovery().login_key()),
        wrapped_key: wire(
            roster
                .wrap_for_recovery(key, &mut os_random())
                .unwrap()
                .to_bytes(),
        ),
        generation: key.generation(),
    }
}

pub fn seal_roster(key: &AccountKey, roster: &VerifiedRoster, base_version: u64) -> PutRecord {
    seal_record(key, &roster.to_record().unwrap(), base_version)
}

pub fn seal_record(key: &AccountKey, content: &RecordContent, base_version: u64) -> PutRecord {
    let id = key.id_key().record_id(content.kind, &content.key);
    let sealed = key
        .record_key()
        .seal(id, base_version + 1, content, &mut os_random())
        .unwrap();
    PutRecord {
        id: RecordId(*id.as_bytes()),
        base_version,
        sealed: Blob(sealed),
    }
}

pub fn open_record(key: &AccountKey, record: &EncryptedRecord) -> RecordContent {
    let id = daze_crypto::RecordId::from_bytes(record.id.0);
    key.record_key()
        .open(id, record.version, &record.sealed.0)
        .unwrap()
}

pub fn rule(name: &str, body: &str) -> RecordContent {
    RecordContent {
        kind: RecordKind::RULE,
        key: name.into(),
        body: Some(body.as_bytes().to_vec()),
    }
}

/// What the devices of an account share, and its first Mac.
pub struct Account {
    pub key: AccountKey,
    pub roster: VerifiedRoster,
    pub roster_version: u64,
    pub recovery: RecoveryKey,
    pub mac: Client,
    /// Every pairing code that was shown.
    pub codes: Vec<String>,
}

impl Account {
    pub fn id(&self) -> AccountId {
        AccountId(*self.key.account_id().as_bytes())
    }

    /// Pairs an iPhone with the Mac through the server.
    pub async fn add_phone(&mut self, server: &Server) -> Client {
        let phone = server.device(Platform::Ios);
        let now = server.now();
        let invite = NewIphoneInvite::start(&self.key, &self.mac.keys, now, &mut os_random());
        let session = PairingSessionId(*invite.session().as_bytes());
        let path = format!("/v1/pairing/{session}");
        let open = OpenPairingRequest {
            session_id: session,
            flow: PairingFlow::AddIphone,
            device: None,
        };
        let _: OpenPairingResponse = self.mac.post("/v1/pairing", &open).await.ok();

        self.codes.push(invite.code().to_string());
        let joining = JoiningIphone::scan(&invite.code(), &phone.keys, now).unwrap();
        let claim = joining.claim(&phone.keys);
        let claim = ClaimPairingRequest {
            device: phone.as_new(),
            proof: Bytes(claim.proof),
        };
        phone.post(&format!("{path}/claim"), &claim).await.done();

        let PairingStatus::Claimed { device, proof } = self.mac.get(&path).await.ok() else {
            panic!("not claimed");
        };
        let claim = daze_crypto::pairing::PairingClaim {
            device: from_proto_keys(&device.keys),
            proof: proof.0,
        };
        let approval = invite
            .verify(&claim, now)
            .unwrap()
            .approve(
                &self.key,
                &self.roster,
                &self.mac.keys,
                now,
                &mut os_random(),
            )
            .unwrap();
        self.approve(&self.mac.clone(), &path, device, approval)
            .await
            .done();

        let grant = grant(phone.get(&path).await.ok());
        let received = joining.accept(&grant.0, &phone.keys, now).unwrap();
        let roster =
            received
                .record_key()
                .open(received.roster_id(), grant.1.version, &grant.1.sealed.0);
        let (key, _) = received.finish(&roster.unwrap()).unwrap();
        assert!(key == self.key);
        phone
    }

    /// Pairs another Mac, which shows the code that `approver` scans.
    pub async fn add_mac(&mut self, server: &Server, approver: &Client) -> Client {
        let mac = server.device(Platform::Macos);
        let now = server.now();
        let waiting = NewMac::start(&mac.keys, now, &mut os_random());
        let session = PairingSessionId(*waiting.session().as_bytes());
        let path = format!("/v1/pairing/{session}");
        let open = OpenPairingRequest {
            session_id: session,
            flow: PairingFlow::AddMac,
            device: Some(mac.as_new()),
        };
        let _: OpenPairingResponse = mac.post("/v1/pairing", &open).await.ok();
        assert_eq!(
            mac.get(&path).await.ok::<PairingStatus>(),
            PairingStatus::Open
        );

        self.codes.push(waiting.code().to_string());
        let approval = ScannedMac::scan(&waiting.code(), &approver.keys, now)
            .unwrap()
            .approve(
                &self.key,
                &self.roster,
                &approver.keys,
                now,
                &mut os_random(),
            )
            .unwrap();
        self.approve(approver, &path, mac.as_new(), approval)
            .await
            .done();
        assert_eq!(
            approver.get(&path).await.ok::<PairingStatus>(),
            PairingStatus::Completed
        );

        let grant = grant(mac.get(&path).await.ok());
        let received = waiting.accept(&grant.0, &mac.keys, now).unwrap();
        let roster =
            received
                .record_key()
                .open(received.roster_id(), grant.1.version, &grant.1.sealed.0);
        let (key, _) = received.finish(&roster.unwrap()).unwrap();
        assert!(key == self.key);
        mac
    }

    pub async fn approve(
        &mut self,
        approver: &Client,
        path: &str,
        device: NewDevice,
        approval: daze_crypto::pairing::Approval,
    ) -> Reply {
        let request = ApprovePairingRequest {
            device,
            generation: self.key.generation(),
            approver: approver.proto_keys(),
            sealed_key: wire(approval.grant.sealed_key.to_bytes()),
            roster: seal_roster(&self.key, &approval.roster, self.roster_version),
        };
        let reply = approver.post(&format!("{path}/approve"), &request).await;
        if reply.status == StatusCode::NO_CONTENT {
            self.roster = approval.roster;
            self.roster_version += 1;
        }
        reply
    }

    pub fn put_records(&self, records: Vec<PutRecord>) -> PutRecordsRequest {
        PutRecordsRequest {
            generation: self.key.generation(),
            records,
        }
    }

    pub async fn write(&self, content: &RecordContent, base: u64) -> PutRecordResult {
        let request = self.put_records(vec![seal_record(&self.key, content, base)]);
        let mut response: PutRecordsResponse = self.mac.post("/v1/records", &request).await.ok();
        response.results.remove(0)
    }

    pub fn calendar(&self, name: &str) -> CalendarId {
        CalendarId(*self.key.id_key().calendar_id(name).as_bytes())
    }

    /// An alert of the calendar `calendar`, sealed for `version`.
    pub fn alert(
        &self,
        calendar: &str,
        event: &str,
        version: u64,
        send_at: i64,
        expires_at: i64,
    ) -> AlertUpload {
        let id = self.key.id_key().snoozed_alert_id(event, "", 0);
        let payload = payload(calendar, event, send_at, expires_at);
        let sealed = self.key.alert_key().seal(
            self.key.id_key().calendar_id(calendar),
            id,
            version,
            &payload,
            &mut os_random(),
        );
        AlertUpload {
            id: AlertId(*id.as_bytes()),
            send_at,
            expires_at,
            sealed: Blob(sealed),
        }
    }

    /// Publishes a set with one alert as the calendar's first, and returns the alert's ID.
    pub async fn publish_one(&self, event: &str, send_at: i64, expires_at: i64) -> AlertId {
        let calendar = format!("calendar of {event}");
        let alert = self.alert(&calendar, event, 1, send_at, expires_at);
        let id = alert.id;
        let change = AlertSetChange::Replace {
            alerts: vec![alert],
        };
        let _: PublishAlertsResponse = self
            .mac
            .publish(self.calendar(&calendar), self.key.generation(), 0, change)
            .await
            .ok();
        id
    }

    /// Opens what was pushed, as the notification extension does.
    pub fn open_push(&self, push: &AlertPush) -> String {
        self.key
            .alert_key()
            .open(
                daze_crypto::CalendarId::from_bytes(push.calendar_id.0),
                daze_crypto::AlertId::from_bytes(push.alert_id.0),
                push.version,
                &push.sealed.0,
            )
            .unwrap()
            .title
    }
}

pub fn payload(calendar: &str, event: &str, send_at: i64, expires_at: i64) -> AlertPayload {
    AlertPayload {
        title: event.into(),
        location: Some(format!("the place of {event}")),
        time: EventTime::Timed {
            start: send_at + 1,
            end: expires_at,
        },
        event: Some(EventRef {
            calendar_key: calendar.into(),
            uid: event.into(),
            occurrence: "20270314T130000Z".into(),
            timing: AlertTiming::Before { minutes: 10 },
        }),
        call: None,
    }
}

pub fn grant(status: PairingStatus) -> (PairingGrant, EncryptedRecord) {
    let PairingStatus::Approved {
        account_id,
        approver,
        sealed_key,
        roster,
    } = status
    else {
        panic!("not approved: {status:?}");
    };
    let grant = PairingGrant {
        account: daze_crypto::AccountId::from_bytes(account_id.0),
        approver: from_proto_keys(&approver),
        sealed_key: SealedAccountKey::from_bytes(&sealed_key.0).unwrap(),
    };
    (grant, roster)
}

pub fn alert_of(push: &daze_server::push::OutgoingPush) -> AlertPush {
    match push.parsed().daze {
        PushBody::Alert(alert) => alert,
        other => panic!("not an alert: {other:?}"),
    }
}

/// A recovery login with everything right about it.
pub fn recovery_login(device: &Client, recovery: &RecoveryKey) -> Request<Body> {
    // The login signature leaves out the body, so it can be made before the body exists.
    let mut draft = device.draft("POST", "/v1/recovery/login", Vec::new());
    let login_signature = recovery.sign_login(&draft.to_sign(&device.keys));
    let request = RecoveryLoginRequest {
        login_key: Bytes(*recovery.recipient().login_key()),
        login_signature: Bytes(login_signature),
        device: device.as_new(),
    };
    draft.body = serde_json::to_vec(&request).unwrap();
    draft.sign(&device.keys)
}

/// A rotation on its way from one device through the server.
pub struct Rotating {
    pub id: RotationId,
    pub rotation: Rotation,
    pub commit: CommitRotationRequest,
    pub new_recovery: Option<RecoveryKey>,
}

impl Rotating {
    pub fn path(&self, rest: &str) -> String {
        format!("/v1/rotations/{}{rest}", self.id)
    }
}

impl Account {
    /// Signs the removal of `remove`, reviewed when the roster was at `reviewed`, opens a
    /// rotation, uploads everything sealed again, and leaves only the commit to do.
    pub async fn prepare_rotation(
        &self,
        server: &Server,
        by: &Client,
        remove: &[&Client],
        reviewed: &RosterPin,
    ) -> Rotating {
        let mut rng = os_random();
        let generation = self.key.generation();
        let started: StartRotationResponse = by
            .post("/v1/rotations", &StartRotationRequest { generation })
            .await
            .ok();
        let remove: Vec<_> = remove.iter().map(|device| device.keys.id()).collect();
        let plan = self
            .roster
            .plan_removal(by.keys.id(), &remove, reviewed)
            .unwrap();
        let remaining: Vec<_> = plan.remaining().iter().map(|it| it.keys.id()).collect();
        let now = server.now();
        let mut new_recovery = None;
        let confirmed = match plan.confirm(&remaining, &by.keys, now).unwrap() {
            Confirmed::Ready(roster) => roster,
            Confirmed::NeedsRecoveryKey(incomplete) => {
                let key = RecoveryKey::generate(&mut rng);
                let roster = incomplete.with_recovery_key(&key, &by.keys, now).unwrap();
                new_recovery = Some(key);
                roster
            }
        };
        let rotation = Rotation::start(&self.key, confirmed, &mut rng).unwrap();
        let id = started.rotation_id;

        let changes = by.changes(0, generation).await;
        assert!(!changes.more);
        let records: Vec<EncryptedRecord> = changes
            .records
            .iter()
            .filter_map(|record| {
                let id = daze_crypto::RecordId::from_bytes(record.id.0);
                let sealed = &record.sealed.0;
                rotation
                    .record(id, record.version, sealed, &mut rng)
                    .unwrap()
            })
            .map(|record| EncryptedRecord {
                id: RecordId(*record.id.as_bytes()),
                version: record.version,
                sealed: Blob(record.sealed),
            })
            .collect();
        let record_count = records.len() as u64;
        if !records.is_empty() {
            by.post(
                &format!("/v1/rotations/{id}/records"),
                &StageRecordsRequest { records },
            )
            .await
            .done();
        }

        let sets: AlertSetsResponse = by.get("/v1/alert-sets").await.ok();
        let mut alert_count = 0;
        for set in sets.sets {
            let path = format!(
                "/v1/alert-sets/{}?since=0&generation={generation}",
                set.calendar_id
            );
            let old: AlertSetResponse = by.get(&path).await.ok();
            let mut staged = Vec::new();
            let mut calendar_id = None;
            for alert in &old.alerts {
                let new = rotation
                    .alert(
                        daze_crypto::CalendarId::from_bytes(set.calendar_id.0),
                        daze_crypto::AlertId::from_bytes(alert.id.0),
                        alert.version,
                        &alert.sealed.0,
                        |ids, event| Some(ids.snoozed_alert_id(&event.uid, "", 0)),
                        &mut rng,
                    )
                    .unwrap()
                    .unwrap();
                calendar_id = Some(CalendarId(*new.calendar.as_bytes()));
                staged.push(EncryptedAlert {
                    id: AlertId(*new.alert.as_bytes()),
                    version: new.version,
                    send_at: alert.send_at,
                    expires_at: alert.expires_at,
                    sealed: Blob(new.sealed),
                });
            }
            let Some(calendar_id) = calendar_id else {
                continue;
            };
            alert_count += staged.len() as u64;
            let sets = vec![StagedAlertSet {
                calendar_id,
                revision: set.revision,
                alerts: staged,
            }];
            by.post(
                &format!("/v1/rotations/{id}/alerts"),
                &StageAlertsRequest { sets },
            )
            .await
            .done();
        }

        let roster = rotation.roster(self.roster_version, &mut rng).unwrap();
        let commit = CommitRotationRequest {
            keys: rotation
                .seal_to_devices(&by.keys, &mut rng)
                .unwrap()
                .into_iter()
                .map(|(device, sealed)| DeviceKey {
                    device_id: DeviceId(*device.as_bytes()),
                    sealed_key: wire(sealed.to_bytes()),
                })
                .collect(),
            roster: EncryptedRecord {
                id: RecordId(*roster.id.as_bytes()),
                version: roster.version,
                sealed: Blob(roster.sealed),
            },
            recovery_login_key: Bytes(*rotation.remaining().recovery().login_key()),
            wrapped_key: wire(rotation.wrap_for_recovery(&mut rng).unwrap().to_bytes()),
            record_count,
            alert_count,
        };
        Rotating {
            id,
            rotation,
            commit,
            new_recovery,
        }
    }

    /// Commits, and goes on with the new key.
    pub async fn commit_rotation(&mut self, by: &Client, rotating: Rotating) {
        let response: CommitRotationResponse = by
            .post(&rotating.path("/commit"), &rotating.commit)
            .await
            .ok();
        self.key = rotating.rotation.new_key().clone();
        assert_eq!(response.generation, self.key.generation());
        self.roster = rotating.rotation.remaining().clone();
        self.roster_version = rotating.commit.roster.version;
        if let Some(recovery) = rotating.new_recovery {
            self.recovery = recovery;
        }
    }

    pub async fn remove(&self, by: &Client, device: &Client) {
        by.delete(&format!("/v1/devices/{}", device.id()))
            .await
            .done();
    }

    pub async fn replace_recovery(&mut self, server: &Server, by: &Client) -> Reply {
        let recovery = RecoveryKey::generate(&mut os_random());
        let roster = self
            .roster
            .with_recovery(&by.keys, recovery.recipient(), server.now())
            .unwrap();
        let request = ReplaceRecoveryRequest {
            recovery: recovery_setup(&self.key, &roster),
            roster: seal_roster(&self.key, &roster, self.roster_version),
        };
        let reply = by.put("/v1/recovery", &request).await;
        if reply.status == StatusCode::NO_CONTENT {
            self.roster = roster;
            self.roster_version += 1;
            self.recovery = recovery;
        }
        reply
    }
}

/// Everything in the database about one account, as text.
pub async fn contents(server: &Server, account: &Account) -> Vec<String> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.columns
         WHERE table_schema = 'public' AND column_name = 'account_id' ORDER BY 1",
    )
    .fetch_all(&server.db.pool)
    .await
    .unwrap();
    let mut rows = Vec::new();
    for table in tables {
        let query = format!("SELECT t::text FROM {table} t WHERE account_id = $1 ORDER BY 1");
        let found: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(query))
            .bind(account.id().0)
            .fetch_all(&server.db.pool)
            .await
            .unwrap();
        rows.extend(found.into_iter().map(|row| format!("{table} {row}")));
    }
    rows
}
