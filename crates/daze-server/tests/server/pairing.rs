use daze_crypto::os_random;
use daze_crypto::pairing::{Approval, NewMac, ScannedMac};
use daze_proto::*;

use crate::common::*;

fn session(byte: u8) -> (PairingSessionId, String) {
    let id = PairingSessionId([byte; 16]);
    (id, format!("/v1/pairing/{id}"))
}

fn add_iphone(session_id: PairingSessionId) -> OpenPairingRequest {
    OpenPairingRequest {
        session_id,
        flow: PairingFlow::AddIphone,
        device: None,
    }
}

fn claim_by(phone: &Client) -> ClaimPairingRequest {
    ClaimPairingRequest {
        device: phone.as_new(),
        proof: Bytes([1; 32]),
    }
}

/// A Mac that shows its code, and an approval of it that is ready to be sent.
async fn waiting_mac(server: &Server, account: &Account) -> (Client, String, Approval) {
    let mac = server.device(Platform::Macos);
    let waiting = NewMac::start(&mac.keys, server.now(), &mut os_random());
    let session_id = PairingSessionId(*waiting.session().as_bytes());
    let open = OpenPairingRequest {
        session_id,
        flow: PairingFlow::AddMac,
        device: Some(mac.as_new()),
    };
    let _: OpenPairingResponse = mac.post("/v1/pairing", &open).await.ok();
    let approval = ScannedMac::scan(&waiting.code(), &account.mac.keys, server.now())
        .unwrap()
        .approve(
            &account.key,
            &account.roster,
            &account.mac.keys,
            server.now(),
            &mut os_random(),
        )
        .unwrap();
    (mac, format!("/v1/pairing/{session_id}"), approval)
}

#[tokio::test]
async fn an_iphone_and_a_second_mac_join_through_the_server() {
    let server = Server::start().await;
    let mut account = server.account().await;
    // Each checks everything the two devices do.
    let phone = account.add_phone(&server).await;
    let mac = account.add_mac(&server, &phone).await;
    let list: DevicesResponse = mac.get("/v1/devices").await.ok();
    assert_eq!(list.devices.len(), 3);
    assert_eq!(list.roster.version, 3);
}

#[tokio::test]
async fn a_code_expires_after_five_minutes_by_the_servers_clock() {
    let server = Server::start().await;
    let mut account = server.account().await;
    let mac = account.mac.clone();
    let phone = server.device(Platform::Ios);
    let (id, path) = session(1);
    let opened: OpenPairingResponse = mac.post("/v1/pairing", &add_iphone(id)).await.ok();
    assert_eq!(opened.expires_at, NOW + 300);
    let (_, mac_path, approval) = waiting_mac(&server, &account).await;
    let (late_mac, ..) = waiting_mac(&server, &account).await;

    server.clock.advance(301);
    phone
        .post(&format!("{path}/claim"), &claim_by(&phone))
        .await
        .error(ErrorCode::PairingExpired);
    mac.get(&path).await.error(ErrorCode::PairingExpired);
    account
        .approve(&mac, &mac_path, late_mac.as_new(), approval)
        .await
        .error(ErrorCode::PairingExpired);

    // Then it is forgotten, whether or not anyone has cleaned up.
    server.clock.advance(60);
    mac.get(&path).await.error(ErrorCode::NotFound);
    phone
        .post(&format!("{path}/claim"), &claim_by(&phone))
        .await
        .error(ErrorCode::NotFound);
    // The ID can be used again.
    let _: OpenPairingResponse = mac.post("/v1/pairing", &add_iphone(id)).await.ok();
}

#[tokio::test]
async fn a_code_still_works_in_its_last_second() {
    let server = Server::start().await;
    let account = server.account().await;
    let phone = server.device(Platform::Ios);
    let (id, path) = session(1);
    let _: OpenPairingResponse = account.mac.post("/v1/pairing", &add_iphone(id)).await.ok();
    server.clock.advance(300);
    phone
        .post(&format!("{path}/claim"), &claim_by(&phone))
        .await
        .done();
}

#[tokio::test]
async fn an_approval_can_be_collected_for_a_minute_longer() {
    let server = Server::start().await;
    let mut account = server.account().await;
    let by = account.mac.clone();
    let (mac, path, approval) = waiting_mac(&server, &account).await;
    account
        .approve(&by, &path, mac.as_new(), approval)
        .await
        .done();
    server.clock.advance(360);
    let status: PairingStatus = mac.get(&path).await.ok();
    assert!(matches!(status, PairingStatus::Approved { .. }));
    server.clock.advance(1);
    mac.get(&path).await.error(ErrorCode::NotFound);
}

#[tokio::test]
async fn of_many_claims_at_once_exactly_one_wins() {
    let server = Server::start().await;
    let account = server.account().await;
    for round in 1..=10 {
        let (id, path) = session(round);
        let _: OpenPairingResponse = account.mac.post("/v1/pairing", &add_iphone(id)).await.ok();
        let phones: Vec<_> = (0..6).map(|_| server.device(Platform::Ios)).collect();
        let claims = phones.iter().map(|phone| {
            let path = format!("{path}/claim");
            async move { phone.post(&path, &claim_by(phone)).await }
        });
        let replies = futures_util::future::join_all(claims).await;
        let won: Vec<_> = (0..6).filter(|n| replies[*n].status.is_success()).collect();
        assert_eq!(won.len(), 1);
        let status: PairingStatus = account.mac.get(&path).await.ok();
        let PairingStatus::Claimed { device, .. } = status else {
            panic!("{status:?}");
        };
        assert_eq!(device, phones[won[0]].as_new());
        for reply in replies.into_iter().filter(|it| !it.status.is_success()) {
            reply.error(ErrorCode::PairingAlreadyUsed);
        }
    }
}

#[tokio::test]
async fn a_claim_can_be_repeated_only_as_it_was() {
    let server = Server::start().await;
    let account = server.account().await;
    let phone = server.device(Platform::Ios);
    let (id, path) = session(1);
    let claim = format!("{path}/claim");
    let _: OpenPairingResponse = account.mac.post("/v1/pairing", &add_iphone(id)).await.ok();
    phone.post(&claim, &claim_by(&phone)).await.done();
    phone.post(&claim, &claim_by(&phone)).await.done();
    let mut other = claim_by(&phone);
    other.proof = Bytes([2; 32]);
    phone
        .post(&claim, &other)
        .await
        .error(ErrorCode::PairingAlreadyUsed);
}

#[tokio::test]
async fn an_approval_can_be_repeated_only_as_it_was() {
    let server = Server::start().await;
    let mut account = server.account().await;
    let by = account.mac.clone();
    let (mac, path, approval) = waiting_mac(&server, &account).await;
    account
        .approve(&by, &path, mac.as_new(), approval.clone())
        .await
        .done();
    account
        .approve(&by, &path, mac.as_new(), approval)
        .await
        .done();
    account.roster_version = 2;
    let again = ScannedMac::scan(
        &NewMac::start(&mac.keys, NOW, &mut os_random()).code(),
        &by.keys,
        NOW,
    )
    .unwrap()
    .approve(
        &account.key,
        &account.roster,
        &by.keys,
        NOW,
        &mut os_random(),
    )
    .unwrap();
    account
        .approve(&by, &path, mac.as_new(), again)
        .await
        .error(ErrorCode::PairingAlreadyUsed);
    let list: DevicesResponse = by.get("/v1/devices").await.ok();
    assert_eq!((list.devices.len(), list.roster.version), (2, 2));
}

#[tokio::test]
async fn an_approval_on_an_old_roster_or_key_does_not_use_up_the_session() {
    let server = Server::start().await;
    let mut account = server.account().await;
    let by = account.mac.clone();
    let (mac, path, approval) = waiting_mac(&server, &account).await;
    account.roster_version = 5;
    let error = account
        .approve(&by, &path, mac.as_new(), approval.clone())
        .await
        .error(ErrorCode::StaleVersion);
    assert_eq!(error.current, Some(1));
    let request = ApprovePairingRequest {
        device: mac.as_new(),
        generation: 2,
        approver: by.proto_keys(),
        sealed_key: wire(approval.grant.sealed_key.to_bytes()),
        roster: seal_roster(&account.key, &approval.roster, 1),
    };
    by.post(&format!("{path}/approve"), &request)
        .await
        .error(ErrorCode::StaleGeneration);
    let list: DevicesResponse = by.get("/v1/devices").await.ok();
    assert_eq!(list.devices.len(), 1);
    account.roster_version = 1;
    account
        .approve(&by, &path, mac.as_new(), approval)
        .await
        .done();
}

#[tokio::test]
async fn only_the_sessions_own_device_can_be_approved_and_only_by_the_sender() {
    let server = Server::start().await;
    let mut account = server.account().await;
    let by = account.mac.clone();
    let (mac, path, approval) = waiting_mac(&server, &account).await;
    let intruder = server.device(Platform::Macos);
    account
        .approve(&by, &path, intruder.as_new(), approval.clone())
        .await
        .error(ErrorCode::InvalidRequest);
    let request = ApprovePairingRequest {
        device: mac.as_new(),
        generation: 1,
        approver: intruder.proto_keys(),
        sealed_key: wire(approval.grant.sealed_key.to_bytes()),
        roster: seal_roster(&account.key, &approval.roster, 1),
    };
    by.post(&format!("{path}/approve"), &request)
        .await
        .error(ErrorCode::InvalidRequest);
}

#[tokio::test]
async fn an_iphones_session_is_approved_only_by_the_mac_that_opened_it() {
    let server = Server::start().await;
    let mut account = server.account().await;
    let other = account.add_phone(&server).await;
    let phone = server.device(Platform::Ios);
    let (id, path) = session(1);
    let _: OpenPairingResponse = account.mac.post("/v1/pairing", &add_iphone(id)).await.ok();
    // Before a claim there is nobody to approve.
    let (_, _, approval) = waiting_mac(&server, &account).await;
    let by = account.mac.clone();
    account
        .approve(&by, &path, phone.as_new(), approval.clone())
        .await
        .error(ErrorCode::InvalidRequest);
    phone
        .post(&format!("{path}/claim"), &claim_by(&phone))
        .await
        .done();
    account
        .approve(&other, &path, phone.as_new(), approval)
        .await
        .error(ErrorCode::NotFound);
}

#[tokio::test]
async fn a_device_of_another_account_cannot_be_paired() {
    let server = Server::start().await;
    let mut account = server.account().await;
    let other = server.account().await.mac;
    let by = account.mac.clone();
    let id = PairingSessionId([1; 16]);
    let open = OpenPairingRequest {
        session_id: id,
        flow: PairingFlow::AddMac,
        device: Some(other.as_new()),
    };
    let _: OpenPairingResponse = other.post("/v1/pairing", &open).await.ok();
    let (_, _, approval) = waiting_mac(&server, &account).await;
    account
        .approve(&by, &format!("/v1/pairing/{id}"), other.as_new(), approval)
        .await
        .error(ErrorCode::AlreadyExists);
    let _: AccountResponse = other.get("/v1/account").await.ok();
}

#[tokio::test]
async fn a_pairing_whose_last_message_was_lost_can_be_repeated() {
    let server = Server::start().await;
    let mut account = server.account().await;
    let by = account.mac.clone();
    let (mac, path, approval) = waiting_mac(&server, &account).await;
    account
        .approve(&by, &path, mac.as_new(), approval)
        .await
        .done();
    // The same Mac shows a new code. It is a member already.
    let id = PairingSessionId([1; 16]);
    let open = OpenPairingRequest {
        session_id: id,
        flow: PairingFlow::AddMac,
        device: Some(mac.as_new()),
    };
    let _: OpenPairingResponse = mac.post("/v1/pairing", &open).await.ok();
    let request = ApprovePairingRequest {
        device: mac.as_new(),
        generation: 1,
        approver: by.proto_keys(),
        sealed_key: Bytes([3; 205]),
        roster: seal_roster(&account.key, &account.roster, 2),
    };
    let path = format!("/v1/pairing/{id}");
    by.post(&format!("{path}/approve"), &request).await.done();
    let status: PairingStatus = mac.get(&path).await.ok();
    assert!(matches!(status, PairingStatus::Approved { .. }));
    let list: DevicesResponse = by.get("/v1/devices").await.ok();
    assert_eq!(list.devices.len(), 2);
}

#[tokio::test]
async fn a_session_exists_only_for_its_two_parties() {
    let server = Server::start().await;
    let account = server.account().await;
    let (phone, stranger) = (server.device(Platform::Ios), server.device(Platform::Ios));
    let member = server.account().await.mac;
    let (id, path) = session(1);
    let _: OpenPairingResponse = account.mac.post("/v1/pairing", &add_iphone(id)).await.ok();
    assert_eq!(
        account.mac.get(&path).await.ok::<PairingStatus>(),
        PairingStatus::Open
    );
    phone
        .post(&format!("{path}/claim"), &claim_by(&phone))
        .await
        .done();
    let status: PairingStatus = phone.get(&path).await.ok();
    assert!(matches!(status, PairingStatus::Claimed { .. }));
    for other in [&stranger, &member] {
        other.get(&path).await.error(ErrorCode::NotFound);
        other.delete(&path).await.error(ErrorCode::NotFound);
    }
    // The other party's ID with one's own signature doesn't help.
    let draft = stranger.draft("GET", &path, Vec::new());
    let signature = draft.to_sign(&phone.keys).sign(&stranger.keys);
    stranger
        .send_raw(draft.with_signature(&phone.keys, signature))
        .await
        .error(ErrorCode::BadSignature);

    phone.delete(&path).await.done();
    account.mac.get(&path).await.error(ErrorCode::NotFound);
}

#[tokio::test]
async fn a_session_id_is_opened_once_and_in_a_flow_that_makes_sense() {
    let server = Server::start().await;
    let account = server.account().await;
    let newcomer = server.device(Platform::Macos);
    let (id, path) = session(1);
    let open = |device: Option<NewDevice>, flow| OpenPairingRequest {
        session_id: id,
        flow,
        device,
    };
    let _: OpenPairingResponse = account.mac.post("/v1/pairing", &add_iphone(id)).await.ok();
    newcomer
        .post(
            "/v1/pairing",
            &open(Some(newcomer.as_new()), PairingFlow::AddMac),
        )
        .await
        .error(ErrorCode::AlreadyExists);
    account.mac.delete(&path).await.done();

    let phone = server.device(Platform::Ios);
    for (client, request) in [
        (&newcomer, open(None, PairingFlow::AddMac)),
        (&phone, open(Some(phone.as_new()), PairingFlow::AddMac)),
        (
            &newcomer,
            open(Some(newcomer.as_new()), PairingFlow::AddIphone),
        ),
    ] {
        client
            .post("/v1/pairing", &request)
            .await
            .error(ErrorCode::InvalidRequest);
    }
    // A stranger can't open a session as a member.
    newcomer
        .post("/v1/pairing", &add_iphone(id))
        .await
        .error(ErrorCode::BadSignature);

    // A Mac's session takes no claims, and a Mac can't make one.
    let _: OpenPairingResponse = newcomer
        .post(
            "/v1/pairing",
            &open(Some(newcomer.as_new()), PairingFlow::AddMac),
        )
        .await
        .ok();
    let claim = format!("{path}/claim");
    phone
        .post(&claim, &claim_by(&phone))
        .await
        .error(ErrorCode::InvalidRequest);
    newcomer
        .post(&claim, &claim_by(&newcomer))
        .await
        .error(ErrorCode::InvalidRequest);
}
