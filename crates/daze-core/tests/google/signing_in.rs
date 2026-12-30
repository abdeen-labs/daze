//! Signing in and out, and where tokens are kept.

use std::sync::{Mutex, OnceLock};

use daze_core::Error;
use daze_core::google::auth::{CALENDARS_SCOPE, SCOPES, SHARING_SCOPE};
use daze_core::platform::SecretStore;
use serde_json::json;

use super::engine_support::{Bench, wait};
use super::fake::{Fake, Trouble, parameters};
use super::{ME, SUB, Signed, event, later, open, sign_in, signed_in};

fn signed_out() -> (super::Folder, Fake, Bench) {
    let fake = Fake::start();
    fake.add_user(SUB, ME);
    let folder = super::Folder::new();
    let bench = open(&folder.database(), Default::default(), &fake);
    (folder, fake, bench)
}

#[test]
fn signing_in_brings_the_account_and_its_calendars() {
    let (_folder, fake, bench) = signed_out();
    let request = bench.engine.begin_google_sign_in(None).unwrap();
    let redirect = fake.agree(&request.url, SUB);
    assert!(redirect.starts_with(&format!("{}:/", request.callback_scheme)));

    let account = wait(bench.engine.complete_google_sign_in(&redirect)).unwrap();
    assert_eq!(account.name.as_deref(), Some(ME));
    assert!(account.can_share && account.can_manage_calendars && !account.needs_sign_in);
    let calendars = bench.engine.calendars().unwrap();
    assert!(calendars.iter().any(|one| one.name == ME));
    // Google's page mustn't learn the address of the user from the link to it.
    assert!(!request.url.contains("example.com"));
}

#[test]
fn a_redirect_that_daze_did_not_ask_for_is_refused_and_leaves_the_real_one_usable() {
    let (_folder, fake, bench) = signed_out();
    let request = bench.engine.begin_google_sign_in(None).unwrap();
    let redirect = fake.agree(&request.url, SUB);
    let state = &parameters(&request.url)["state"];

    let forged = redirect.replace(state.as_str(), "somebody-elses-state");
    let elsewhere = redirect.replace(&request.callback_scheme, "com.example.other");
    for bad in [forged.as_str(), elsewhere.as_str(), "not an address"] {
        let refused = wait(bench.engine.complete_google_sign_in(bad));
        assert!(matches!(refused, Err(Error::InvalidData(_))), "{bad}");
    }
    assert!(fake.token_requests().is_empty());
    wait(bench.engine.complete_google_sign_in(&redirect)).unwrap();

    let again = wait(bench.engine.complete_google_sign_in(&redirect));
    assert!(again.is_err(), "a redirect works once");
}

#[test]
fn a_user_who_declines_is_told_so_and_no_account_appears() {
    let (_folder, _fake, bench) = signed_out();
    let request = bench.engine.begin_google_sign_in(None).unwrap();
    let state = &parameters(&request.url)["state"];
    let scheme = &request.callback_scheme;
    let redirect = format!("{scheme}:/oauth2redirect?error=access_denied&state={state}");
    let error = wait(bench.engine.complete_google_sign_in(&redirect)).unwrap_err();
    assert!(error.to_string().contains("canceled"), "{error}");
    assert!(bench.engine.accounts().unwrap().is_empty());
}

#[test]
fn a_sign_in_left_open_too_long_has_to_be_started_again() {
    let (_folder, fake, bench) = signed_out();
    let request = bench.engine.begin_google_sign_in(None).unwrap();
    let redirect = fake.agree(&request.url, SUB);
    later(&bench, 31);
    assert!(wait(bench.engine.complete_google_sign_in(&redirect)).is_err());
}

#[test]
fn permissions_the_user_leaves_out_are_missed_only_where_they_matter() {
    let (_folder, fake, bench) = signed_out();
    let all_but = |left_out: &[&str]| {
        let kept: Vec<&str> = SCOPES
            .into_iter()
            .filter(|scope| !left_out.contains(scope))
            .collect();
        kept.join(" ")
    };

    let request = bench.engine.begin_google_sign_in(None).unwrap();
    let without_events = all_but(&["https://www.googleapis.com/auth/calendar.events"]);
    let redirect = fake.agree_to(&request.url, SUB, &without_events);
    assert!(wait(bench.engine.complete_google_sign_in(&redirect)).is_err());
    assert!(bench.engine.accounts().unwrap().is_empty());

    let request = bench.engine.begin_google_sign_in(None).unwrap();
    let redirect = fake.agree_to(
        &request.url,
        SUB,
        &all_but(&[SHARING_SCOPE, CALENDARS_SCOPE]),
    );
    let account = wait(bench.engine.complete_google_sign_in(&redirect)).unwrap();
    assert!(!account.can_share && !account.can_manage_calendars);
}

#[test]
fn a_client_id_that_cannot_be_one_is_refused() {
    let bench = Bench::new();
    for bad in [
        "",
        "abc",
        "a b.apps.googleusercontent.com",
        ".apps.googleusercontent.com",
        "a/b.apps.googleusercontent.com",
    ] {
        assert!(bench.engine.set_google_client_id(bad).is_err(), "{bad}");
    }
    assert!(bench.engine.begin_google_sign_in(None).is_err());
}

fn refreshes(signed: &Signed) -> usize {
    let requests = signed.fake.token_requests();
    let refreshes = requests
        .iter()
        .filter(|one| one["grant_type"] == "refresh_token");
    refreshes.count()
}

#[test]
fn calls_at_the_same_time_share_one_new_access_token() {
    let signed = signed_in();
    for n in 0..5 {
        let id = format!("team{n}@group.calendar.google.com");
        signed.fake.add_calendar(SUB, &id, &id, "owner", json!({}));
    }
    signed.sync();
    assert_eq!(refreshes(&signed), 0, "the first token is still good");
    later(&signed, 61);
    assert_eq!(wait(signed.engine.refresh_due_calendars()).unwrap(), 6);
    assert_eq!(refreshes(&signed), 1);
}

#[test]
fn an_access_token_google_stops_taking_early_is_replaced_without_the_user_noticing() {
    let signed = signed_in();
    signed.fake.expire_access_tokens();
    signed.sync();
    assert_eq!(refreshes(&signed), 1);
    assert!(!signed.engine.accounts().unwrap()[0].needs_sign_in);
}

#[test]
fn after_a_revoked_login_unsent_edits_wait_for_the_next_sign_in() {
    let signed = signed_in();
    signed
        .fake
        .put(ME, event("lunch", "Lunch", "2027-01-05T12:00"));
    signed.sync();
    signed.fake.revoke_all();
    signed.edit("2027-01-05T12:00", super::EditScope::ThisEvent, |draft| {
        draft.title = "Late lunch".to_string();
    });
    assert!(wait(signed.engine.refresh_account(&signed.account)).is_err());

    let account = &signed.engine.accounts().unwrap()[0];
    assert!(account.needs_sign_in);
    assert_eq!((account.name.as_deref(), account.unsent), (Some(ME), 1));
    assert_eq!(signed.find("2027-01-05T12:00").title, "Late lunch");
    let asked = signed.fake.token_requests().len();
    later(&signed, 120);
    wait(signed.engine.refresh_due_calendars()).unwrap();
    assert_eq!(
        signed.fake.token_requests().len(),
        asked,
        "it isn't tried again"
    );

    let request = signed
        .engine
        .begin_google_sign_in(Some(&signed.account))
        .unwrap();
    assert_eq!(parameters(&request.url)["login_hint"], SUB);
    let redirect = signed.fake.agree(&request.url, SUB);
    let account = wait(signed.engine.complete_google_sign_in(&redirect)).unwrap();
    assert_eq!(account.id, signed.account);
    signed.send();
    assert_eq!(signed.fake.event(ME, "lunch")["summary"], "Late lunch");
    assert_eq!(signed.unsent(), 0);
}

#[test]
fn a_token_server_that_is_down_does_not_sign_anyone_out() {
    let signed = signed_in();
    signed.fake.expire_access_tokens();
    signed
        .fake
        .trouble("POST", "/token", Trouble::Refuse(503, "backendError"));
    assert!(wait(signed.engine.refresh_account(&signed.account)).is_err());
    assert!(!signed.engine.accounts().unwrap()[0].needs_sign_in);
    signed.sync();
}

#[test]
fn two_accounts_with_the_same_calendar_and_event_ids_stay_apart() {
    let signed = signed_in();
    let shared = "family@group.calendar.google.com";
    signed.fake.add_user("2", "other@example.com");
    signed
        .fake
        .add_calendar(SUB, shared, "Family", "owner", json!({}));
    signed
        .fake
        .add_calendar("2", shared, "Family", "reader", json!({}));
    signed
        .fake
        .put(shared, event("trip", "Trip", "2027-01-05T09:00"));
    let other = sign_in(&signed, &signed.fake, "2");
    signed.sync();

    let shown = signed.january();
    assert_eq!(shown.len(), 2);
    assert_ne!(shown[0].event_id, shown[1].event_id);
    assert_ne!(shown[0].calendar_id, shown[1].calendar_id);
    let editable = shown.iter().filter(|one| one.can_edit).count();
    assert_eq!(editable, 1, "each has its own rights");

    wait(signed.engine.sign_out(&other, false)).unwrap();
    let left = signed.january();
    assert_eq!(left.len(), 1);
    assert!(left[0].can_edit);
    assert_eq!(signed.engine.accounts().unwrap().len(), 1);
    signed.sync();
}

#[test]
fn signing_out_on_one_device_keeps_the_others_signed_in_unless_asked() {
    let signed = signed_in();
    let other_device = open(
        &signed.folder.0.join("other.db"),
        Default::default(),
        &signed.fake,
    );
    sign_in(&other_device, &signed.fake, SUB);

    let key = daze_core::platform::google_login_key(&signed.account);
    assert!(signed.secrets.get(&key).unwrap().is_some());
    wait(signed.engine.sign_out(&signed.account, false)).unwrap();
    assert!(signed.secrets.get(&key).unwrap().is_none());
    assert!(signed.fake.has_login(SUB));

    let account = other_device.engine.accounts().unwrap()[0].id.clone();
    wait(other_device.engine.sign_out(&account, true)).unwrap();
    assert!(!signed.fake.has_login(SUB));
}

#[test]
fn signing_out_everywhere_removes_nothing_when_google_cannot_be_asked() {
    let signed = signed_in();
    signed.fake.set_offline(true);
    assert!(wait(signed.engine.sign_out(&signed.account, true)).is_err());
    assert_eq!(signed.engine.accounts().unwrap().len(), 1);
    signed.fake.set_offline(false);
    signed.sync();
}

/// Keeps everything that is logged, by every test in this program.
struct Log(Mutex<String>);

impl log::Log for Log {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        let line = format!("{}: {}\n", record.target(), record.args());
        self.0.lock().unwrap().push_str(&line);
    }

    fn flush(&self) {}
}

#[test]
fn no_token_code_or_verifier_reaches_the_database_the_log_or_an_error() {
    static LOG: OnceLock<Log> = OnceLock::new();
    let log = LOG.get_or_init(|| Log(Mutex::default()));
    log::set_logger(log).unwrap();
    log::set_max_level(log::LevelFilter::Trace);

    let mut errors = Vec::new();
    let (folder, fake, bench) = signed_out();
    let request = bench.engine.begin_google_sign_in(None).unwrap();
    let redirect = fake.agree(&request.url, SUB);
    fake.trouble("POST", "/token", Trouble::Refuse(400, "invalid_request"));
    let failed = wait(bench.engine.complete_google_sign_in(&redirect));
    errors.push(failed.unwrap_err());
    let account = sign_in(&bench, &fake, SUB);
    let mut secrets = fake.tokens();
    for (status, reason) in [(400, "invalid"), (403, "forbidden"), (500, "backendError")] {
        fake.trouble("GET", "calendarList", Trouble::Refuse(status, reason));
        errors.push(wait(bench.engine.refresh_account(&account)).unwrap_err());
    }
    fake.trouble("GET", "calendarList", Trouble::LostAnswer);
    errors.push(wait(bench.engine.refresh_account(&account)).unwrap_err());
    fake.revoke_all();
    errors.push(wait(bench.engine.refresh_account(&account)).unwrap_err());

    for form in fake.token_requests() {
        for name in ["code", "code_verifier", "refresh_token"] {
            secrets.extend(form.get(name).cloned());
        }
    }
    assert!(secrets.len() >= 5);
    drop(bench);
    let mut written = Vec::new();
    for file in std::fs::read_dir(&folder.0).unwrap() {
        written.extend(std::fs::read(file.unwrap().path()).unwrap());
    }
    let written = String::from_utf8_lossy(&written).into_owned();
    let logged = log.0.lock().unwrap().clone();
    assert!(written.contains("accounts") && logged.contains("has to sign in again"));
    let said: Vec<String> = errors.iter().map(|e| format!("{e} {e:?}")).collect();
    for secret in secrets {
        assert!(!written.contains(&secret), "in the database");
        assert!(!logged.contains(&secret), "in the log");
        assert!(!said.concat().contains(&secret), "in an error");
    }
}
