use axum::http::StatusCode;
use daze_proto::*;

use crate::common::*;

const CHANNEL: ChannelId = ChannelId([4; 16]);
const TOKEN: &str = "a-token-that-only-google-was-told";

fn path() -> String {
    format!("/v1/channels/{CHANNEL}")
}

fn channel(calendar: u8) -> PutChannelRequest {
    PutChannelRequest {
        calendar_id: CalendarId([calendar; 16]),
        token: Sensitive(TOKEN.into()),
        expires_at: NOW + 24 * 60 * 60,
    }
}

async fn notice(server: &Server, channel: ChannelId, token: &str, state: &str) {
    let status = server
        .google(&[
            ("X-Goog-Channel-ID", &channel.to_string()),
            ("X-Goog-Channel-Token", token),
            ("X-Goog-Resource-State", state),
            (
                "X-Goog-Resource-URI",
                "https://example.test/me@example.test",
            ),
        ])
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

/// The tokens of the devices a sync push went to, and the calendars in it.
fn syncs(pushes: &[daze_server::push::OutgoingPush]) -> Vec<(String, Vec<CalendarId>)> {
    let mut syncs: Vec<_> = pushes
        .iter()
        .map(|push| {
            assert_eq!(push.collapse_id.as_deref(), Some("sync"));
            assert_eq!(push.priority, 5);
            let PushBody::Sync {
                mut calendars,
                google,
            } = push.parsed().daze
            else {
                panic!("not a sync");
            };
            assert!(google);
            calendars.sort();
            (push.token.0.clone(), calendars)
        })
        .collect();
    syncs.sort();
    syncs
}

#[tokio::test]
async fn a_channel_is_registered_listed_changed_and_deleted() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    account.mac.put(&path(), &channel(1)).await.done();
    // Again, with what Google answered.
    let mut request = channel(2);
    request.expires_at = NOW + 100;
    account.mac.put(&path(), &request).await.done();
    let list: ChannelsResponse = phone.get("/v1/channels").await.ok();
    assert_eq!(
        list.channels,
        [Channel {
            id: CHANNEL,
            calendar_id: CalendarId([2; 16]),
            created_by: account.mac.id(),
            expires_at: NOW + 100,
        }]
    );
    server.clock.advance(100);
    let list: ChannelsResponse = phone.get("/v1/channels").await.ok();
    assert_eq!(list.channels, []);

    phone.delete(&path()).await.done();
    phone.delete(&path()).await.error(ErrorCode::NotFound);
    request.token = Sensitive("short".into());
    phone
        .put(&path(), &request)
        .await
        .error(ErrorCode::InvalidRequest);
}

#[tokio::test]
async fn a_notice_reaches_macs_at_once_and_iphones_combined() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    account.mac.register_push(&token(&account.mac)).await;
    account.mac.put(&path(), &channel(1)).await.done();
    let (mac, phone) = (token(&account.mac), token(&phone));
    let ids = |numbers: &[u8]| -> Vec<CalendarId> {
        numbers.iter().map(|n| CalendarId([*n; 16])).collect()
    };
    let both = |calendars: &[u8]| {
        let mut both = vec![
            (mac.clone(), ids(calendars)),
            (phone.clone(), ids(calendars)),
        ];
        both.sort();
        both
    };

    notice(&server, CHANNEL, TOKEN, "exists").await;
    assert_eq!(syncs(&server.send_due().await), both(&[1]));

    // Two more within the half hour: the Mac hears of each.
    server.clock.advance(60);
    notice(&server, CHANNEL, TOKEN, "exists").await;
    assert_eq!(syncs(&server.send_due().await), [(mac.clone(), ids(&[1]))]);
    account.mac.put(&path(), &channel(2)).await.done();
    notice(&server, CHANNEL, TOKEN, "exists").await;
    assert_eq!(syncs(&server.send_due().await), [(mac.clone(), ids(&[2]))]);

    // The iPhone hears of both when its time comes.
    server.clock.advance(30 * 60 - 61);
    assert_eq!(server.send_due().await, []);
    server.clock.advance(1);
    assert_eq!(
        syncs(&server.send_due().await),
        [(phone.clone(), ids(&[1, 2]))]
    );
    server.clock.advance(60 * 60);
    assert_eq!(server.send_due().await, []);
}

#[tokio::test]
async fn more_calendars_than_fit_are_sent_as_all_of_them() {
    let server = Server::start().await;
    let (account, _) = server.account_with_phone().await;
    for calendar in 0..=MAX_CALENDARS_PER_SYNC as u8 {
        account.mac.put(&path(), &channel(calendar)).await.done();
        notice(&server, CHANNEL, TOKEN, "exists").await;
    }
    let pushes = server.send_due().await;
    assert_eq!(syncs(&pushes)[0].1, []);
}

#[tokio::test]
async fn a_notice_that_proves_nothing_does_nothing_and_looks_the_same() {
    let server = Server::start().await;
    let (account, _) = server.account_with_phone().await;
    account.mac.put(&path(), &channel(1)).await.done();
    notice(&server, CHANNEL, "wrong", "exists").await;
    notice(&server, ChannelId([5; 16]), TOKEN, "exists").await;
    // Google's first notice, which only says that the channel works.
    notice(&server, CHANNEL, TOKEN, "sync").await;
    assert_eq!(server.google(&[]).await, StatusCode::NO_CONTENT);
    server.clock.advance(24 * 60 * 60);
    notice(&server, CHANNEL, TOKEN, "exists").await;
    assert_eq!(server.count("SELECT count(*) FROM sync_pushes").await, 0);
}

#[tokio::test]
async fn a_removed_device_can_no_longer_pose_as_google() {
    const OTHER: ChannelId = ChannelId([5; 16]);
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    account.mac.register_push(&token(&account.mac)).await;
    phone.put(&path(), &channel(1)).await.done();
    let others = format!("/v1/channels/{OTHER}");
    account.mac.put(&others, &channel(2)).await.done();
    // Nor by setting a token that it knows for another device's channel.
    let mut known = channel(2);
    known.token = Sensitive("k".repeat(32));
    phone
        .put(&others, &known)
        .await
        .error(ErrorCode::AlreadyExists);
    account.remove(&account.mac, &phone).await;
    server.send_due().await;

    notice(&server, CHANNEL, TOKEN, "exists").await;
    notice(&server, OTHER, &known.token.0, "exists").await;
    assert_eq!(server.send_due().await, []);
    // The channels of the devices that stay go on working.
    notice(&server, OTHER, TOKEN, "exists").await;
    assert_eq!(
        syncs(&server.send_due().await),
        [(token(&account.mac), vec![CalendarId([2; 16])])]
    );
}

#[tokio::test]
async fn a_channel_ends_after_a_month_whatever_was_asked_for() {
    let server = Server::start().await;
    let account = server.account().await;
    let mut request = channel(1);
    request.expires_at = i64::MAX;
    account.mac.put(&path(), &request).await.done();
    server.clock.advance(32 * 24 * 60 * 60);
    let list: ChannelsResponse = account.mac.get("/v1/channels").await.ok();
    assert_eq!(list.channels, []);
}

#[tokio::test]
async fn google_gets_the_same_answer_when_the_database_is_down() {
    let server = Server::start().await;
    server.db.pool.close().await;
    notice(&server, CHANNEL, TOKEN, "exists").await;
}
