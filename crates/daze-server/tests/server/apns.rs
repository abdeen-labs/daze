//! The client for Apple's push service, against a local server that answers as Apple's
//! documentation says. Nothing here has been tried on the real one.

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes as Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri, Version};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use daze_proto::*;
use daze_server::apns::{ApnsClient, ApnsConfig, ApnsHosts};
use daze_server::push::{OutgoingPush, PushError, PushKind, Pusher, Reason};
use daze_server::testing::ManualClock;

use crate::common::NOW;

struct Seen {
    version: Version,
    path: String,
    headers: HeaderMap,
    body: Vec<u8>,
}

#[derive(Default)]
struct FakeApple {
    seen: Mutex<Vec<Seen>>,
    answers: Mutex<Vec<(u16, &'static str)>>,
}

async fn handle(
    State(apple): State<Arc<FakeApple>>,
    version: Version,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    apple.seen.lock().unwrap().push(Seen {
        version,
        path: uri.path().into(),
        headers,
        body: body.to_vec(),
    });
    let answer = apple.answers.lock().unwrap().pop();
    let (status, body) = answer.unwrap_or((200, ""));
    let status = StatusCode::from_u16(status).unwrap();
    (status, [("retry-after", "7")], body).into_response()
}

async fn serve(apple: Arc<FakeApple>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = Router::new().fallback(handle).with_state(apple);
    tokio::spawn(async move { axum::serve(listener, router).await });
    format!("http://{address}")
}

struct Setup {
    client: ApnsClient,
    clock: Arc<ManualClock>,
    production: Arc<FakeApple>,
    development: Arc<FakeApple>,
    public_key: Vec<u8>,
}

async fn setup() -> Setup {
    use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
    // Made for this test and gone with it.
    let algorithm = &ECDSA_P256_SHA256_FIXED_SIGNING;
    let random = aws_lc_rs::rand::SystemRandom::new();
    let key = EcdsaKeyPair::generate_pkcs8(algorithm, &random).unwrap();
    let pair = EcdsaKeyPair::from_pkcs8(algorithm, key.as_ref()).unwrap();
    let text = STANDARD.encode(key.as_ref());
    let label = "PRIVATE KEY";
    let config = ApnsConfig {
        key_pem: format!("-----BEGIN {label}-----\n{text}\n-----END {label}-----\n"),
        key_id: "KEYID12345".into(),
        team_id: "TEAMID1234".into(),
        topic: "dev.abdeen.calendar".into(),
    };
    let (production, development) = (Arc::default(), Arc::default());
    let hosts = ApnsHosts {
        production: serve(Arc::clone(&production)).await,
        development: serve(Arc::clone(&development)).await,
    };
    let clock = Arc::new(ManualClock::new(NOW));
    Setup {
        client: ApnsClient::with_hosts(config, hosts, clock.clone()).unwrap(),
        clock,
        production,
        development,
        public_key: pair.public_key().as_ref().to_vec(),
    }
}

fn push(environment: PushEnvironment) -> OutgoingPush {
    OutgoingPush {
        token: Sensitive("ab".repeat(32)),
        environment,
        kind: PushKind::Alert,
        priority: 10,
        expiration: NOW + 60,
        collapse_id: Some("the-alert".into()),
        apns_id: [0xAB; 16],
        payload: b"{\"aps\":{}}".to_vec(),
    }
}

#[tokio::test]
async fn a_push_is_sent_as_apple_documents_it() {
    let setup = setup().await;
    let alert = push(PushEnvironment::Production);
    setup.client.push(alert.clone()).await.unwrap();
    let background = OutgoingPush {
        kind: PushKind::Background,
        priority: 5,
        collapse_id: None,
        ..push(PushEnvironment::Development)
    };
    setup.client.push(background).await.unwrap();

    let seen = setup.production.seen.lock().unwrap();
    let [first] = &seen[..] else {
        panic!("{} requests", seen.len());
    };
    let header = |name: &str| first.headers[name].to_str().unwrap();
    assert_eq!(first.version, Version::HTTP_2);
    assert_eq!(first.path, format!("/3/device/{}", "ab".repeat(32)));
    assert_eq!(first.body, alert.payload);
    assert_eq!(header("apns-topic"), "dev.abdeen.calendar");
    assert_eq!(header("apns-push-type"), "alert");
    assert_eq!(header("apns-priority"), "10");
    assert_eq!(header("apns-expiration"), (NOW + 60).to_string());
    assert_eq!(header("apns-collapse-id"), "the-alert");
    assert_eq!(header("apns-id"), "abababab-abab-abab-abab-abababababab");

    // The provider token, checked as Apple would.
    let token = header("authorization").strip_prefix("bearer ").unwrap();
    let (signed, signature) = token.rsplit_once('.').unwrap();
    let decode = |part: &str| URL_SAFE_NO_PAD.decode(part).unwrap();
    aws_lc_rs::signature::UnparsedPublicKey::new(
        &aws_lc_rs::signature::ECDSA_P256_SHA256_FIXED,
        &setup.public_key,
    )
    .verify(signed.as_bytes(), &decode(signature))
    .unwrap();
    let (head, claims) = signed.split_once('.').unwrap();
    let head: serde_json::Value = serde_json::from_slice(&decode(head)).unwrap();
    let claims: serde_json::Value = serde_json::from_slice(&decode(claims)).unwrap();
    assert_eq!(
        (&head["alg"], &head["kid"]),
        (&"ES256".into(), &"KEYID12345".into())
    );
    assert_eq!(
        claims,
        serde_json::json!({ "iss": "TEAMID1234", "iat": NOW })
    );

    let seen = setup.development.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    // Development tokens belong to debug builds, which have a bundle ID of their own.
    assert_eq!(seen[0].headers["apns-topic"], "dev.abdeen.calendar.debug");
    assert_eq!(seen[0].headers["apns-push-type"], "background");
    assert_eq!(seen[0].headers["apns-priority"], "5");
    assert!(!seen[0].headers.contains_key("apns-collapse-id"));
}

#[tokio::test]
async fn the_provider_token_is_used_for_45_minutes() {
    let setup = setup().await;
    let bearer = async || {
        setup
            .client
            .push(push(PushEnvironment::Production))
            .await
            .unwrap();
        let seen = setup.production.seen.lock().unwrap();
        seen.last().unwrap().headers["authorization"].clone()
    };
    let first = bearer().await;
    setup.clock.advance(45 * 60 - 1);
    assert_eq!(bearer().await, first);
    setup.clock.advance(1);
    assert_ne!(bearer().await, first);
}

#[tokio::test]
async fn an_expired_provider_token_is_replaced_but_not_more_often_than_apple_allows() {
    let setup = setup().await;
    let refused = (403, r#"{"reason":"ExpiredProviderToken"}"#);
    let mut tokens = Vec::new();
    for wait in [0, 1, 20 * 60, 0] {
        setup.clock.advance(wait);
        setup.production.answers.lock().unwrap().push(refused);
        let result = setup.client.push(push(PushEnvironment::Production)).await;
        assert!(matches!(result, Err(PushError::Temporary { .. })));
        let seen = setup.production.seen.lock().unwrap();
        tokens.push(seen.last().unwrap().headers["authorization"].clone());
    }
    assert_eq!(tokens[0], tokens[1]);
    assert_eq!(tokens[0], tokens[2], "found too old with this request");
    assert_ne!(tokens[2], tokens[3]);
}

#[tokio::test]
async fn apples_answers_and_broken_connections_become_errors() {
    let setup = setup().await;
    for (status, body, expected) in [
        (
            410,
            r#"{"reason":"Unregistered","timestamp":1700000000999}"#,
            PushError::Unregistered {
                since: Some(1_700_000_000),
            },
        ),
        (400, r#"{"reason":"BadDeviceToken"}"#, PushError::BadToken),
        (
            503,
            "not JSON",
            PushError::Temporary {
                reason: Reason::new("NoReasonGiven"),
                retry_after: Some(7),
            },
        ),
    ] {
        setup
            .production
            .answers
            .lock()
            .unwrap()
            .push((status, body));
        let result = setup.client.push(push(PushEnvironment::Production)).await;
        assert_eq!(result, Err(expected));
    }

    // One that takes the connection and hangs up.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hangs_up = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            drop(listener.accept().await);
        }
    });
    let nobody = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    };
    let hosts = ApnsHosts {
        production: hangs_up,
        development: nobody,
    };
    let client = ApnsClient::with_hosts(test_config(), hosts, setup.clock.clone()).unwrap();
    let result = client.push(push(PushEnvironment::Production)).await;
    assert!(
        matches!(result, Err(PushError::Unknown { .. })),
        "{result:?}"
    );
    let result = client.push(push(PushEnvironment::Development)).await;
    assert!(
        matches!(result, Err(PushError::Temporary { .. })),
        "{result:?}"
    );
}

fn test_config() -> ApnsConfig {
    use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
    let random = aws_lc_rs::rand::SystemRandom::new();
    let key = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &random).unwrap();
    let label = "PRIVATE KEY";
    ApnsConfig {
        key_pem: format!(
            "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
            STANDARD.encode(key.as_ref())
        ),
        key_id: "KEYID12345".into(),
        team_id: "TEAMID1234".into(),
        topic: "dev.abdeen.calendar".into(),
    }
}

#[test]
fn a_key_that_cannot_sign_is_found_out_at_once_and_not_repeated() {
    let config = ApnsConfig {
        key_pem: "very secret nonsense".into(),
        ..test_config()
    };
    assert!(!format!("{config:?}").contains("nonsense"));
    let error = ApnsClient::new(config, Arc::new(ManualClock::new(NOW))).err();
    assert!(!error.unwrap().to_string().contains("nonsense"));
}
