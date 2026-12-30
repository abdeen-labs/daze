use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use axum::body::Body;
use axum::http::Request;
use daze_app::PushResult;
use daze_core::recur::EditScope;
use daze_sync::ThisDevice;
use serde_json::json;
use tower::ServiceExt;

use crate::common::*;
use crate::engine_support::*;
use crate::fake::{CLIENT_ID, Fake};

const SUB: &str = "100200300";
const ME: &str = "me@example.com";

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A device that is signed in to the same Google account as the others.
async fn device(server: &Server, kind: ThisDevice, google: &Fake) -> (Device, Folder) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let number = NEXT.fetch_add(1, Ordering::SeqCst);
    let name = format!("daze-app-{}-{number}", std::process::id());
    let folder = Folder(std::env::temp_dir().join(name));
    let _ = std::fs::remove_dir_all(&folder.0);
    std::fs::create_dir(&folder.0).unwrap();
    let bench = on_disk(&folder.0.join("daze.db"), google.endpoints());
    bench.engine.set_google_client_id(CLIENT_ID).unwrap();
    let request = bench.engine.begin_google_sign_in(None).unwrap();
    let redirect = google.agree(&request.url, SUB);
    let account = bench.engine.complete_google_sign_in(&redirect).await;
    let account = account.unwrap().id;
    bench.engine.refresh_account(&account).await.unwrap();
    bench.engine.refresh_due_calendars().await.unwrap();
    (server.device(kind, bench), folder)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_notice_from_google_reaches_the_phone_and_alerts_beyond_google_are_shared() {
    let server = Server::start().await;
    let google = Arc::new(Fake::start());
    google.add_user(SUB, ME);
    google.put(
        ME,
        json!({
            "id": "review",
            "summary": "Review",
            "start": { "dateTime": "2027-01-05T10:00:00-05:00" },
            "end": { "dateTime": "2027-01-05T11:00:00-05:00" },
            "reminders": { "useDefault": true },
        }),
    );
    let (mac, _mac_folder) = device(&server, ThisDevice::Mac, &google).await;
    mac.create_account(&server).await;
    let (phone, _phone_folder) = device(&server, ThisDevice::Iphone, &google).await;
    phone.join(&mac).await;
    phone.sync().await;

    // More than Google has room for.
    let there = mac.find("2027-01-05T10:00");
    let mut draft = mac
        .engine
        .draft_for_editing(&there.event_id, &there.key)
        .unwrap();
    draft.alerts = Some([5, 10, 15, 20, 25, 30, 35].map(before).to_vec());
    mac.engine.save_event(&draft, EditScope::AllEvents).unwrap();
    let account = mac.engine.accounts().unwrap().remove(0).id;
    mac.engine.refresh_account(&account).await.unwrap();
    mac.sync().await;
    phone.sync().await;
    assert_eq!(phone.due("2027-01-06T00:00:00Z").len(), 7);
    assert_eq!(server.schedule().await.len(), 7);
    phone.sync().await;
    assert_eq!(phone.due("2027-01-06T00:00:00Z").len(), 7);

    // One channel does for both devices.
    let channels = google.channels();
    assert_eq!(channels.len(), 1);
    google.edit(ME, "review", json!({ "summary": "Moved online" }));
    let notice = Request::post("/v1/google/notifications")
        .header("X-Goog-Channel-ID", channels[0]["id"].as_str().unwrap())
        .header(
            "X-Goog-Channel-Token",
            channels[0]["token"].as_str().unwrap(),
        )
        .header("X-Goog-Resource-State", "exists")
        .header("X-Goog-Resource-ID", "resource")
        .header("X-Goog-Message-Number", "10")
        .body(Body::empty())
        .unwrap();
    let answer = server.router.clone().oneshot(notice).await.unwrap();
    assert!(answer.status().is_success());
    let pushes = server.pushes_due().await;
    assert!(!pushes.is_empty());
    assert_eq!(phone.find("2027-01-05T10:00").title, "Review");
    let result = phone.app.handle_push(pushes[0].payload.clone()).await;
    assert_eq!(result.unwrap(), PushResult::Synced);
    assert_eq!(phone.find("2027-01-05T10:00").title, "Moved online");
}
