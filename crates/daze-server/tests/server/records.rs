use std::collections::BTreeMap;

use daze_proto::*;

use crate::common::*;

#[tokio::test]
async fn a_record_is_written_read_and_overwritten() {
    let server = Server::start().await;
    let account = server.account().await;
    let first = account.write(&rule("lunch", "at noon"), 0).await;
    assert_eq!(first, PutRecordResult::Stored { version: 1 });
    let second = account.write(&rule("lunch", "at one"), 1).await;
    assert_eq!(second, PutRecordResult::Stored { version: 2 });
    let id = seal_record(&account.key, &rule("lunch", ""), 0).id;
    let record: EncryptedRecord = account.mac.get(&format!("/v1/records/{id}")).await.ok();
    assert_eq!(record.version, 2);
    assert_eq!(open_record(&account.key, &record), rule("lunch", "at one"));
    account
        .mac
        .get(&format!("/v1/records/{}", RecordId([1; 16])))
        .await
        .error(ErrorCode::NotFound);
}

#[tokio::test]
async fn a_stale_write_gets_the_current_record_and_holds_up_no_other() {
    let server = Server::start().await;
    let account = server.account().await;
    account.write(&rule("a", "one"), 0).await;
    account.write(&rule("a", "two"), 1).await;
    let request = account.put_records(vec![
        seal_record(&account.key, &rule("a", "old"), 1),
        seal_record(&account.key, &rule("a new one", "x"), 0),
        seal_record(&account.key, &rule("never written", "x"), 3),
    ]);
    let response: PutRecordsResponse = account.mac.post("/v1/records", &request).await.ok();
    let [
        PutRecordResult::Stale {
            current: Some(current),
        },
        PutRecordResult::Stored { version: 1 },
        PutRecordResult::Stale { current: None },
    ] = &response.results[..]
    else {
        panic!("{response:?}");
    };
    assert_eq!(current.version, 2);
    assert_eq!(open_record(&account.key, current), rule("a", "two"));
    // As if it were new, which it isn't.
    let result = account.write(&rule("a", "x"), 0).await;
    assert!(matches!(
        result,
        PutRecordResult::Stale { current: Some(_) }
    ));
}

#[tokio::test]
async fn a_retry_with_the_same_bytes_is_stored_and_is_no_new_change() {
    let server = Server::start().await;
    let account = server.account().await;
    let request = account.put_records(vec![seal_record(&account.key, &rule("a", "x"), 0)]);
    let first: PutRecordsResponse = account.mac.post("/v1/records", &request).await.ok();
    let cursor = account.mac.changes(0, 1).await.cursor;
    let second: PutRecordsResponse = account.mac.post("/v1/records", &request).await.ok();
    assert_eq!(first, second);
    assert_eq!(account.mac.changes(cursor, 1).await.records, []);
}

#[tokio::test]
async fn of_two_devices_writing_at_once_one_is_stale() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    account.write(&rule("a", "x"), 0).await;
    for base in 1..=10 {
        let write = |client: &Client, text| {
            let record = seal_record(&account.key, &rule("a", text), base);
            let request = account.put_records(vec![record]);
            let client = client.clone();
            async move {
                let response: PutRecordsResponse = client.post("/v1/records", &request).await.ok();
                response.results
            }
        };
        let (one, two) = tokio::join!(write(&account.mac, "mac"), write(&phone, "phone"));
        let stored = [one, two]
            .concat()
            .iter()
            .filter(|it| matches!(it, PutRecordResult::Stored { .. }))
            .count();
        assert_eq!(stored, 1);
    }
}

#[tokio::test]
async fn impossible_writes_and_an_old_generation_are_refused() {
    let server = Server::start().await;
    let account = server.account().await;
    let record = seal_record(&account.key, &rule("a", "x"), 0);
    let post = async |records: Vec<PutRecord>, generation| {
        let request = PutRecordsRequest {
            generation,
            records,
        };
        account.mac.post("/v1/records", &request).await
    };
    let invalid = [
        vec![],
        vec![record.clone(), record.clone()],
        vec![PutRecord {
            base_version: u64::MAX,
            ..record.clone()
        }],
        vec![PutRecord {
            sealed: Blob(vec![0; 44]),
            ..record.clone()
        }],
        vec![PutRecord {
            sealed: Blob(vec![0; MAX_SEALED_RECORD_LEN + 1]),
            ..record.clone()
        }],
    ];
    for records in invalid {
        post(records, 1).await.error(ErrorCode::InvalidRequest);
    }
    let error = post(vec![record], 2)
        .await
        .error(ErrorCode::StaleGeneration);
    assert_eq!(error.generation, Some(1));
    account
        .mac
        .get("/v1/changes?since=0&generation=7")
        .await
        .error(ErrorCode::StaleGeneration);
    for query in [
        "",
        "?since=0",
        "?since=-1&generation=1",
        "?since=0&generation=1&limit=0",
        "?since=0&generation=1&limit=501",
    ] {
        account
            .mac
            .get(&format!("/v1/changes{query}"))
            .await
            .error(ErrorCode::InvalidRequest);
    }
}

#[tokio::test]
async fn changes_have_records_alert_sets_and_dismissals_in_order() {
    let server = Server::start().await;
    let account = server.account().await;
    let start = account.mac.changes(0, 1).await;
    assert_eq!(start.records.len(), 1, "the roster");
    account.write(&rule("a", "x"), 0).await;
    let alert = account.publish_one("event", NOW + 10, NOW + 20).await;
    account.mac.dismiss(alert, NOW + 10).await.done();
    let all = account.mac.changes(start.cursor, 1).await;
    assert_eq!(all.records.len(), 1);
    assert_eq!(
        all.alert_sets,
        [AlertSetRevision {
            calendar_id: account.calendar("calendar of event"),
            revision: 1,
        }]
    );
    assert_eq!(
        all.dismissals,
        [Dismissal {
            alert_id: alert,
            send_at: NOW + 10,
        }]
    );
    assert!(!all.more);

    // One at a time, they come in the order they were made.
    let mut cursor = start.cursor;
    let mut kinds = Vec::new();
    loop {
        let path = format!("/v1/changes?since={cursor}&generation=1&limit=1");
        let page: ChangesResponse = account.mac.get(&path).await.ok();
        kinds.push((
            page.records.len(),
            page.alert_sets.len(),
            page.dismissals.len(),
        ));
        cursor = page.cursor;
        if !page.more {
            break;
        }
    }
    assert_eq!(kinds, [(1, 0, 0), (0, 1, 0), (0, 0, 1)]);
    let nothing = account.mac.changes(cursor, 1).await;
    assert_eq!((nothing.cursor, nothing.more), (cursor, false));
}

#[tokio::test]
async fn a_page_ends_early_when_its_records_are_large() {
    let server = Server::start().await;
    let account = server.account().await;
    let records: Vec<PutRecord> = (1..=20)
        .map(|n| PutRecord {
            id: RecordId([n; 16]),
            base_version: 0,
            sealed: Blob(vec![n; MAX_SEALED_RECORD_LEN]),
        })
        .collect();
    let _: PutRecordsResponse = account
        .mac
        .post("/v1/records", &account.put_records(records))
        .await
        .ok();
    let first = account.mac.changes(0, 1).await;
    assert!(first.more && first.records.len() < 21);
    let second = account.mac.changes(first.cursor, 1).await;
    assert!(!second.more);
    assert_eq!(first.records.len() + second.records.len(), 21);
}

#[tokio::test]
async fn stale_writes_that_would_bring_back_too_much_are_refused_whole() {
    let server = Server::start().await;
    let account = server.account().await;
    let large = |n: u8, sealed: usize| PutRecord {
        id: RecordId([n; 16]),
        base_version: 0,
        sealed: Blob(vec![n; sealed]),
    };
    let stored: Vec<_> = (1..=20).map(|n| large(n, MAX_SEALED_RECORD_LEN)).collect();
    let request = account.put_records(stored);
    let _: PutRecordsResponse = account.mac.post("/v1/records", &request).await.ok();
    // A retry gets nothing back, so its size doesn't matter.
    let again: PutRecordsResponse = account.mac.post("/v1/records", &request).await.ok();
    assert_eq!(
        again.results,
        vec![PutRecordResult::Stored { version: 1 }; 20]
    );

    let new = large(100, 100);
    let mut small: Vec<_> = (1..=20).map(|n| large(n, 100)).collect();
    small.push(new.clone());
    account
        .mac
        .post("/v1/records", &account.put_records(small.clone()))
        .await
        .error(ErrorCode::TooLarge);
    account
        .mac
        .get(&format!("/v1/records/{}", new.id))
        .await
        .error(ErrorCode::NotFound);
    // Half of them fit, and each result has its own record.
    let request = account.put_records(small.split_off(10));
    let response: PutRecordsResponse = account.mac.post("/v1/records", &request).await.ok();
    assert_eq!(response.results.len(), 11);
    for (n, result) in (11..=20).zip(&response.results) {
        let PutRecordResult::Stale {
            current: Some(current),
        } = result
        else {
            panic!("not stale");
        };
        assert_eq!(current.id, RecordId([n; 16]));
        assert_eq!(current.sealed.0, vec![n; MAX_SEALED_RECORD_LEN]);
    }
    assert_eq!(response.results[10], PutRecordResult::Stored { version: 1 });
}

/// A device that pages while others write must end up with everything, which is what numbering
/// changes under a lock is for.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paging_misses_nothing_while_others_write() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    let mut writers = Vec::new();
    for writer in 0..6u8 {
        let client = if writer % 2 == 0 {
            &account.mac
        } else {
            &phone
        }
        .clone();
        writers.push(tokio::spawn(async move {
            for round in 0..25u8 {
                // A few of each one's own, overwritten again and again.
                let record = PutRecord {
                    id: RecordId([writer * 10 + round % 5; 16]),
                    base_version: u64::from(round / 5),
                    sealed: Blob(vec![round; 60]),
                };
                let request = PutRecordsRequest {
                    generation: 1,
                    records: vec![record],
                };
                let response: PutRecordsResponse = client.post("/v1/records", &request).await.ok();
                assert!(matches!(
                    response.results[0],
                    PutRecordResult::Stored { .. }
                ));
            }
        }));
    }
    let mut copy = BTreeMap::new();
    let mut cursor = 0;
    let mut last_round = false;
    loop {
        let path = format!("/v1/changes?since={cursor}&generation=1&limit=3");
        let page: ChangesResponse = account.mac.get(&path).await.ok();
        assert!(page.cursor >= cursor);
        cursor = page.cursor;
        for record in page.records {
            let before = copy.insert(record.id, record.clone());
            assert!(before.is_none_or(|before| before.version <= record.version));
        }
        if last_round && !page.more {
            break;
        }
        last_round = writers.iter().all(|writer| writer.is_finished());
    }
    for writer in writers {
        writer.await.unwrap();
    }
    let fresh = account.mac.changes(0, 1).await;
    assert_eq!(fresh.records.len(), 6 * 5 + 1);
    let fresh: BTreeMap<_, _> = fresh.records.into_iter().map(|it| (it.id, it)).collect();
    assert!(copy == fresh);
}
