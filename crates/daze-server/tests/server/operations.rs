use std::net::{IpAddr, SocketAddr};

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use daze_proto::*;
use daze_server::testing::TestDatabase;
use daze_server::{Config, Rate, cleanup, db};
use tower::ServiceExt;

use crate::common::*;

const FEW: Rate = Rate {
    burst: 3,
    per_second: 0.1,
};

/// The request as it arrives through a proxy at `peer`.
fn from(mut request: Request<Body>, peer: &str, headers: &[&'static str]) -> Request<Body> {
    let peer: IpAddr = peer.parse().unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::new(peer, 1234)));
    for value in headers {
        request
            .headers_mut()
            .append("x-real-ip", value.parse().unwrap());
    }
    request
}

fn behind_a_proxy(config: &mut Config) {
    config.rate_limits.per_address = FEW;
    config.client_address_header = Some("x-real-ip".parse().unwrap());
}

#[tokio::test]
async fn too_many_requests_from_one_address_have_to_wait() {
    let server = Server::start_with(|config| config.rate_limits.per_address = FEW).await;
    let device = server.device(Platform::Macos);
    let send = async |peer: &str| {
        let request = device
            .draft("GET", "/v1/account", Vec::new())
            .sign(&device.keys);
        device.send_raw(from(request, peer, &[])).await
    };
    for _ in 0..3 {
        send("192.0.2.1").await.error(ErrorCode::BadSignature);
    }
    let error = send("192.0.2.1").await.error(ErrorCode::RateLimited);
    assert_eq!(error.retry_after, Some(10));
    send("192.0.2.2").await.error(ErrorCode::BadSignature);
    server.clock.advance(10);
    send("192.0.2.1").await.error(ErrorCode::BadSignature);
}

#[tokio::test]
async fn an_address_that_the_client_made_up_does_not_count() {
    let server = Server::start_with(behind_a_proxy).await;
    let device = server.device(Platform::Macos);
    let send = async |values: &[&'static str]| {
        let request = device
            .draft("GET", "/v1/account", Vec::new())
            .sign(&device.keys);
        device.send_raw(from(request, "10.0.0.1", values)).await
    };
    // The proxy added the last one each time, to the same header or a new one.
    send(&["192.0.2.1"]).await.error(ErrorCode::BadSignature);
    send(&["198.51.100.1", "192.0.2.1"])
        .await
        .error(ErrorCode::BadSignature);
    send(&["198.51.100.2, 192.0.2.1"])
        .await
        .error(ErrorCode::BadSignature);
    send(&["198.51.100.3", "192.0.2.1"])
        .await
        .error(ErrorCode::RateLimited);
    // Without a sound value, all count as the proxy.
    for values in [&["198.51.100.4", "nonsense"][..], &["198.51.100.5,"], &[]] {
        send(values).await.error(ErrorCode::BadSignature);
    }
    send(&["198.51.100.6", ""])
        .await
        .error(ErrorCode::RateLimited);
}

#[tokio::test]
async fn a_device_has_a_limit_that_nobody_else_can_use_up() {
    let server = Server::start_with(|config| config.rate_limits.per_device = FEW).await;
    let mac = server.account().await.mac;
    let stranger = server.device(Platform::Macos);
    for _ in 0..10 {
        let draft = mac.draft("GET", "/v1/account", Vec::new());
        let signature = draft.to_sign(&mac.keys).sign(&stranger.keys);
        mac.send_raw(draft.with_signature(&mac.keys, signature))
            .await
            .error(ErrorCode::BadSignature);
    }
    let mut accepted = 0;
    while mac.get("/v1/account").await.status.is_success() {
        accepted += 1;
    }
    // Creating the account may have counted.
    assert!((2..=3).contains(&accepted));
    mac.get("/v1/account").await.error(ErrorCode::RateLimited);
}

#[tokio::test]
async fn what_needs_no_account_has_a_limit_of_its_own() {
    let server = Server::start_with(|config| config.rate_limits.newcomers = FEW).await;
    for _ in 0..3 {
        let mac = server.device(Platform::Macos);
        let new = NewAccount::make(&mac, Some("guess".into()));
        mac.post("/v1/accounts", &new.request)
            .await
            .error(ErrorCode::InvalidInvite);
    }
    let mac = server.device(Platform::Macos);
    let new = NewAccount::make(&mac, Some("guess".into()));
    mac.post("/v1/accounts", &new.request)
        .await
        .error(ErrorCode::RateLimited);
    let recovery = daze_crypto::RecoveryKey::generate(&mut daze_crypto::os_random());
    mac.send_raw(recovery_login(&mac, &recovery))
        .await
        .error(ErrorCode::RateLimited);
}

#[tokio::test]
async fn health_says_whether_the_database_answers() {
    let server = Server::start().await;
    let health = async || {
        let request = Request::get("/health").body(Body::empty()).unwrap();
        let response = server.router.clone().oneshot(request).await.unwrap();
        response.status().as_u16()
    };
    assert_eq!(health().await, 200);
    server.db.pool.close().await;
    assert_eq!(health().await, 503);
}

#[tokio::test]
async fn an_unreachable_database_is_an_outage_and_not_a_mistake_of_the_client() {
    let server = Server::start().await;
    let mac = server.account().await.mac;
    server.db.pool.close().await;
    let error = mac.get("/v1/account").await.error(ErrorCode::Unavailable);
    assert!(error.retry_after.is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn instances_that_start_together_migrate_once() {
    let database = TestDatabase::create_empty().await;
    let all = (0..8).map(|_| db::migrate(&database.pool));
    // Running one twice fails, because its tables exist.
    for result in futures_util::future::join_all(all).await {
        result.unwrap();
    }
}

#[tokio::test]
async fn a_newer_schema_is_left_alone_and_a_different_one_is_refused() {
    let database = TestDatabase::create().await;
    sqlx::query("INSERT INTO schema_migrations VALUES (999, '\\x00')")
        .execute(&database.pool)
        .await
        .unwrap();
    db::migrate(&database.pool).await.unwrap();
    sqlx::query("UPDATE schema_migrations SET checksum = '\\x00' WHERE version = 1")
        .execute(&database.pool)
        .await
        .unwrap();
    assert!(db::migrate(&database.pool).await.is_err());
}

#[tokio::test]
async fn what_has_ended_is_deleted_in_time() {
    let server = Server::start().await;
    let (account, _) = server.account_with_phone().await;
    account.publish_one("sent", NOW, NOW + 100).await;
    server.send_due().await;
    account.mac.dismiss(AlertId([1; 16]), NOW).await.done();
    let channel = PutChannelRequest {
        calendar_id: CalendarId([1; 16]),
        token: Sensitive("t".repeat(32)),
        expires_at: NOW + 100,
    };
    account
        .mac
        .put(&format!("/v1/channels/{}", ChannelId([1; 16])), &channel)
        .await
        .done();
    let clean_up = async |after: i64| cleanup::run(&server.db.pool, NOW + after).await.unwrap();

    clean_up(120).await;
    assert!(server.count("SELECT count(*) FROM request_nonces").await > 0);
    assert_eq!(server.count("SELECT count(*) FROM alerts").await, 0);
    assert_eq!(server.count("SELECT count(*) FROM channels").await, 0);
    // Remembered for longer, in case the event is extended.
    assert_eq!(server.count("SELECT count(*) FROM deliveries").await, 1);
    clean_up(8 * 24 * 60 * 60).await;
    for query in [
        "SELECT count(*) FROM request_nonces",
        "SELECT count(*) FROM pairing_sessions",
        "SELECT count(*) FROM deliveries",
        "SELECT count(*) FROM due_alerts",
        "SELECT count(*) FROM dismissals",
        "SELECT count(*) FROM dismiss_pushes",
    ] {
        assert_eq!(server.count(query).await, 0, "{query}");
    }
}
