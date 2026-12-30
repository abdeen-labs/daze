//! Over a real connection, as in the app.

use std::sync::Arc;

use daze_core::platform::MemorySecretStore;

use crate::common::*;
use daze_sync::*;

fn connect(host: &str) -> SyncClient {
    SyncClient::connect(
        &ServerAddress::new(host).unwrap(),
        ThisDevice::Mac,
        Arc::new(MemorySecretStore::default()),
        Arc::new(MemoryStateStore::default()),
    )
    .unwrap()
}

#[tokio::test]
async fn the_real_connection_carries_signed_requests_and_errors() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let server = Server::start_at(&host).await;
    // The client uses the real clock here.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    server.clock.set(now);
    let router = server.router.clone();
    let serving = tokio::spawn(async move { axum::serve(listener, router).await });

    let client = connect(&host);
    let draft = client.draft_recovery_key();
    let text = draft.text();
    let groups: Vec<&str> = text.split('-').collect();
    let key = draft
        .confirm(draft.groups_to_confirm().map(|at| groups[at]))
        .unwrap();
    let refused = client.create_account(Some("WRONG"), "Mac", &key).await;
    assert_eq!(refused.unwrap_err(), Error::InvalidInvite);
    let invite = server.invite().await;
    client
        .create_account(Some(&invite), "Mac", &key)
        .await
        .unwrap();
    assert_eq!(client.devices().await.unwrap().devices[0].name, "Mac");

    serving.abort();
    let _ = serving.await;
    let error = client.devices().await.unwrap_err();
    assert_eq!(error, Error::Offline);
}
