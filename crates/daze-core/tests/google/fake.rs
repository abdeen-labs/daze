//! A stand-in for Google: the endpoints Daze uses, over real HTTP on this machine.
//!
//! It does what the documentation says, and each rule that isn't obvious names its page.
//! Pages are relative to <https://developers.google.com/workspace/calendar/api/>. Where the
//! documentation says nothing, the comment starts with "Assumed".

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use daze_core::google::http::Endpoints;
use daze_core::model::{CalendarId, Event, EventTime, Recurrence, Window, Zone};
use daze_core::recur;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use url::Url;

pub const CLIENT_ID: &str = "1234-test.apps.googleusercontent.com";

/// What goes wrong with the next request that matches.
#[derive(Clone, Copy, Debug)]
pub enum Trouble {
    /// An error with this status and reason, as in `guides/errors`.
    Refuse(u16, &'static str),
    /// It arrives and is carried out, but the answer is lost.
    LostAnswer,
    /// It is carried out, and the answer takes longer than the test.
    Stuck,
}

#[derive(Clone, Debug)]
pub struct Seen {
    pub method: String,
    /// Without the query, percent-decoded.
    pub path: String,
    pub query: HashMap<String, String>,
    pub if_match: Option<String>,
    pub body: Value,
}

struct User {
    email: String,
    /// The user's calendar list, by calendar.
    list: BTreeMap<String, Value>,
}

struct CalendarData {
    resource: Value,
    events: BTreeMap<String, Value>,
    /// The change each event last had, for sync tokens and etags.
    revisions: HashMap<String, u64>,
    acl: Vec<Value>,
}

struct Code {
    user: String,
    challenge: String,
    redirect: String,
    scopes: String,
}

#[derive(Default)]
struct State {
    users: BTreeMap<String, User>,
    calendars: BTreeMap<String, CalendarData>,
    codes: HashMap<String, Code>,
    /// Refresh tokens and access tokens, with the user they are for.
    refresh: HashMap<String, String>,
    access: HashMap<String, String>,
    revision: u64,
    list_revisions: HashMap<(String, String), u64>,
    /// Sync tokens from before this are too old.
    oldest: u64,
    page_size: usize,
    offline: bool,
    troubles: VecDeque<(String, String, Trouble)>,
    seen: Vec<Seen>,
    token_requests: Vec<HashMap<String, String>>,
    counter: u64,
    channels: Vec<Value>,
    odd_instance_ids: bool,
}

pub struct Fake {
    state: Arc<Mutex<State>>,
    port: u16,
}

type Reply = (u16, Value);

fn problem(status: u16, reason: &str) -> Reply {
    // The shape in `guides/errors`.
    (
        status,
        json!({ "error": {
            "errors": [{ "domain": "global", "reason": reason, "message": "A message." }],
            "code": status,
            "message": "A message.",
        }}),
    )
}

/// "Fields you specify replace existing values", null deletes one, objects are merged and
/// arrays replaced: `guides/performance` and `v3/reference/events/patch`.
fn merge(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(target), Value::Object(patch)) => {
            for (key, value) in patch {
                if value.is_null() {
                    target.remove(key);
                } else if value.is_object() && target.get(key).is_some_and(Value::is_object) {
                    merge(target.get_mut(key).unwrap(), value);
                } else {
                    let mut fresh = value.clone();
                    if let Value::Object(fresh) = &mut fresh {
                        fresh.retain(|_, value| !value.is_null());
                    }
                    target.insert(key.clone(), fresh);
                }
            }
        }
        (target, patch) => *target = patch.clone(),
    }
}

impl Fake {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(State {
            page_size: 100,
            revision: 1,
            ..State::default()
        }));
        let shared = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let state = shared.clone();
                std::thread::spawn(move || {
                    let _ = serve(stream, &state);
                });
            }
        });
        Self { state, port }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn endpoints(&self) -> Endpoints {
        let base = format!("http://127.0.0.1:{}", self.port);
        Endpoints {
            authorize: "https://accounts.google.com/o/oauth2/v2/auth".to_string(),
            token: format!("{base}/token"),
            revoke: format!("{base}/revoke"),
            api: format!("{base}/calendar/v3"),
        }
    }

    /// Adds a user with a primary calendar, whose ID is the user's address.
    pub fn add_user(&self, sub: &str, email: &str) {
        self.state().users.insert(
            sub.to_string(),
            User {
                email: email.to_string(),
                list: BTreeMap::new(),
            },
        );
        self.add_calendar(sub, email, email, "owner", json!({ "primary": true }));
    }

    /// Puts a calendar on a user's list, and creates it if nobody has it yet.
    pub fn add_calendar(&self, sub: &str, id: &str, name: &str, role: &str, more: Value) {
        let mut state = self.state();
        let resource = json!({ "id": id, "summary": name, "timeZone": "America/New_York" });
        state
            .calendars
            .entry(id.to_string())
            .or_insert(CalendarData {
                resource,
                events: BTreeMap::new(),
                revisions: HashMap::new(),
                acl: Vec::new(),
            });
        let mut entry = json!({
            "id": id,
            "summary": name,
            "timeZone": "America/New_York",
            "colorId": "14",
            "backgroundColor": "#9fe1e7",
            "foregroundColor": "#000000",
            "selected": true,
            "accessRole": role,
            "defaultReminders": [{ "method": "popup", "minutes": 30 }],
            "conferenceProperties": { "allowedConferenceSolutionTypes": ["hangoutsMeet"] },
        });
        merge(&mut entry, &more);
        state.put_entry(sub, id, entry);
    }

    /// Changes a user's list as another device of theirs would.
    pub fn change_entry(&self, sub: &str, id: &str, patch: Value) {
        let mut state = self.state();
        let mut entry = state.users[sub].list[id].clone();
        merge(&mut entry, &patch);
        state.put_entry(sub, id, entry);
    }

    /// Stores an event as it is, as if made on Google's site.
    pub fn put(&self, calendar: &str, event: Value) -> Value {
        self.state().store(calendar, event)
    }

    /// Changes an event as someone else would.
    pub fn edit(&self, calendar: &str, id: &str, patch: Value) -> Value {
        let mut state = self.state();
        let mut event = state.calendars[calendar].events[id].clone();
        merge(&mut event, &patch);
        state.store(calendar, event)
    }

    /// Deletes an event as someone else would.
    pub fn remove(&self, calendar: &str, id: &str) {
        let mut state = self.state();
        state.store(calendar, json!({ "id": id, "status": "cancelled" }));
    }

    pub fn event(&self, calendar: &str, id: &str) -> Value {
        let state = self.state();
        let calendar = &state.calendars[calendar];
        calendar.events.get(id).cloned().unwrap_or(Value::Null)
    }

    /// Every event that isn't deleted.
    pub fn events(&self, calendar: &str) -> Vec<Value> {
        let state = self.state();
        let events = state.calendars[calendar].events.values();
        events
            .filter(|event| event["status"] != "cancelled")
            .cloned()
            .collect()
    }

    pub fn list_entry(&self, sub: &str, id: &str) -> Value {
        let state = self.state();
        let entry = state.users[sub].list.get(id);
        entry.cloned().unwrap_or(Value::Null)
    }

    pub fn calendar(&self, id: &str) -> Value {
        let state = self.state();
        let calendar = state.calendars.get(id);
        calendar.map_or(Value::Null, |calendar| calendar.resource.clone())
    }

    pub fn channels(&self) -> Vec<Value> {
        self.state().channels.clone()
    }

    pub fn set_offline(&self, offline: bool) {
        self.state().offline = offline;
    }

    pub fn set_page_size(&self, size: usize) {
        self.state().page_size = size;
    }

    /// Makes every sync token handed out so far too old.
    pub fn expire_sync_tokens(&self) {
        let mut state = self.state();
        state.revision += 1;
        state.oldest = state.revision;
    }

    /// Google's IDs for occurrences look different from what Daze guesses.
    pub fn use_odd_instance_ids(&self) {
        self.state().odd_instance_ids = true;
    }

    /// Something goes wrong with the next request with this method whose path has this text.
    pub fn trouble(&self, method: &str, path: &str, trouble: Trouble) {
        let entry = (method.to_string(), path.to_string(), trouble);
        self.state().troubles.push_back(entry);
    }

    /// Ends every login, as when the user removes Daze on their account page.
    pub fn revoke_all(&self) {
        let mut state = self.state();
        state.refresh.clear();
        state.access.clear();
    }

    /// Ends access tokens only, which happens each hour.
    pub fn expire_access_tokens(&self) {
        self.state().access.clear();
    }

    pub fn has_login(&self, sub: &str) -> bool {
        self.state().refresh.values().any(|user| user == sub)
    }

    /// Every token given out, to look for in places where none may be.
    pub fn tokens(&self) -> Vec<String> {
        let state = self.state();
        let tokens = state.refresh.keys().chain(state.access.keys());
        tokens.cloned().collect()
    }

    pub fn token_requests(&self) -> Vec<HashMap<String, String>> {
        self.state().token_requests.clone()
    }

    /// API requests since the last call.
    pub fn take_seen(&self) -> Vec<Seen> {
        std::mem::take(&mut self.state().seen)
    }

    /// Plays the user who opens the sign-in page and agrees. Returns where the browser is
    /// sent at the end.
    pub fn agree(&self, page: &str, sub: &str) -> String {
        let scope = parameters(page)["scope"].clone();
        self.agree_to(page, sub, &scope)
    }

    /// The same, with some permissions left out, which users can do:
    /// <https://developers.google.com/identity/protocols/oauth2/native-app>.
    pub fn agree_to(&self, page: &str, sub: &str, scopes: &str) -> String {
        let query = parameters(page);
        assert_eq!(query["client_id"], CLIENT_ID);
        assert_eq!(query["response_type"], "code");
        assert_eq!(query["code_challenge_method"], "S256");
        let mut state = self.state();
        state.counter += 1;
        let code = format!("4/secret-code-{}", state.counter);
        let redirect = query["redirect_uri"].clone();
        state.codes.insert(
            code.clone(),
            Code {
                user: sub.to_string(),
                challenge: query["code_challenge"].clone(),
                redirect: redirect.clone(),
                scopes: scopes.to_string(),
            },
        );
        let answer: String = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("state", &query["state"])
            .append_pair("code", &code)
            .append_pair("scope", scopes)
            .finish();
        format!("{redirect}?{answer}")
    }
}

pub fn parameters(url: &str) -> HashMap<String, String> {
    let url = Url::parse(url).unwrap();
    url.query_pairs().into_owned().collect()
}

type Request = (String, Url, HashMap<String, String>, Vec<u8>);

fn read_request(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next()?.to_string(), parts.next()?.to_string());
    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let Some((name, value)) = line.trim().split_once(':') else {
            break;
        };
        headers.insert(name.to_ascii_lowercase(), value.trim().to_string());
    }
    let length = headers.get("content-length").and_then(|n| n.parse().ok());
    let mut body = vec![0; length.unwrap_or(0)];
    reader.read_exact(&mut body).ok()?;
    let url = Url::parse(&format!("http://fake{target}")).ok()?;
    Some((method, url, headers, body))
}

fn serve(mut stream: TcpStream, state: &Mutex<State>) -> std::io::Result<()> {
    let Some((method, url, headers, body)) = read_request(&stream) else {
        return Ok(());
    };
    let (reply, trouble) = {
        let mut state = state.lock().unwrap();
        if state.offline {
            return Ok(());
        }
        let path = percent_decoded(url.path());
        let at = state
            .troubles
            .iter()
            .position(|(verb, part, _)| *verb == method && path.contains(part));
        let trouble = at.and_then(|at| state.troubles.remove(at)).map(|one| one.2);
        if url.path().starts_with("/calendar/") {
            state.note(&method, &url, &headers, &body);
        }
        match trouble {
            Some(Trouble::Refuse(status, reason)) => (problem(status, reason), trouble),
            _ => (state.handle(&method, &url, &headers, &body), trouble),
        }
    };
    match trouble {
        Some(Trouble::LostAnswer) => return Ok(()),
        Some(Trouble::Stuck) => std::thread::sleep(Duration::from_secs(20)),
        _ => {}
    }
    let (status, json) = reply;
    let body = if json.is_null() {
        String::new()
    } else {
        json.to_string()
    };
    write!(
        stream,
        "HTTP/1.1 {status} Status\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
         connection: close\r\n\r\n{body}",
        body.len()
    )
}

fn percent_decoded(path: &str) -> String {
    let path = path
        .replace('+', "%2B")
        .replace('&', "%26")
        .replace('=', "%3D");
    let mut pairs = url::form_urlencoded::parse(path.as_bytes());
    pairs
        .next()
        .map(|(path, _)| path.into_owned())
        .unwrap_or_default()
}

impl State {
    fn note(&mut self, method: &str, url: &Url, headers: &HashMap<String, String>, body: &[u8]) {
        self.seen.push(Seen {
            method: method.to_string(),
            path: percent_decoded(url.path().trim_start_matches("/calendar/v3")),
            query: url.query_pairs().into_owned().collect(),
            if_match: headers.get("if-match").cloned(),
            body: serde_json::from_slice(body).unwrap_or(Value::Null),
        });
    }

    fn handle(
        &mut self,
        method: &str,
        url: &Url,
        headers: &HashMap<String, String>,
        body: &[u8],
    ) -> Reply {
        if url.path() == "/token" {
            return self.token(body);
        }
        if url.path() == "/revoke" {
            let form: HashMap<String, String> =
                url::form_urlencoded::parse(body).into_owned().collect();
            // Revoking one token ends all of the user's grants to the project:
            // <https://developers.google.com/identity/protocols/oauth2/native-app>.
            let Some(user) = form.get("token").and_then(|token| self.refresh.get(token)) else {
                return (400, json!({ "error": "invalid_token" }));
            };
            let user = user.clone();
            self.refresh.retain(|_, other| *other != user);
            self.access.retain(|_, other| *other != user);
            return (200, json!({}));
        }
        let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
        let json: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        let token = headers
            .get("authorization")
            .and_then(|value| value.strip_prefix("Bearer "));
        let Some(user) = token.and_then(|token| self.access.get(token)).cloned() else {
            return problem(401, "authError");
        };
        let path: Vec<String> = url
            .path_segments()
            .unwrap()
            .skip(2)
            .map(percent_decoded)
            .collect();
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        let etag = headers.get("if-match").map(String::as_str);
        match (method, path.as_slice()) {
            ("GET", ["colors"]) => (
                200,
                json!({
                    "kind": "calendar#colors",
                    "calendar": { "14": { "background": "#9fe1e7", "foreground": "#1d1d1d" } },
                    "event": {
                        "1": { "background": "#a4bdfc", "foreground": "#1d1d1d" },
                        "11": { "background": "#dc2127", "foreground": "#1d1d1d" },
                    },
                }),
            ),
            ("GET", ["users", "me", "calendarList"]) => self.calendar_list(&user, &query),
            ("PATCH", ["users", "me", "calendarList", id]) => {
                self.patch_entry(&user, id, &query, &json)
            }
            ("DELETE", ["users", "me", "calendarList", id]) => {
                let Some(entry) = self.users[&user].list.get(*id) else {
                    return problem(404, "notFound");
                };
                if entry["primary"] == true {
                    return problem(400, "invalid");
                }
                self.put_entry(&user, id, json!({ "id": id, "deleted": true }));
                (204, Value::Null)
            }
            ("POST", ["calendars"]) => self.create_calendar(&user, &json),
            ("PATCH", ["calendars", id]) => {
                if self.role(&user, id) != "owner" {
                    return problem(403, "forbidden");
                }
                merge(&mut self.calendars.get_mut(*id).unwrap().resource, &json);
                let mut entry = self.users[&user].list[*id].clone();
                merge(&mut entry, &json);
                self.put_entry(&user, id, entry);
                (200, self.calendars[*id].resource.clone())
            }
            ("DELETE", ["calendars", id]) => {
                if self.role(&user, id) != "owner" {
                    return problem(403, "forbidden");
                }
                // "Deletes a secondary calendar", v3/reference/calendars/delete.
                if self.users[&user].list[*id]["primary"] == true {
                    return problem(400, "invalid");
                }
                self.calendars.remove(*id);
                let users: Vec<String> = self.users.keys().cloned().collect();
                for user in users {
                    if self.users[&user].list.contains_key(*id) {
                        self.put_entry(&user, id, json!({ "id": id, "deleted": true }));
                    }
                }
                (204, Value::Null)
            }
            (_, ["calendars", id, "acl", rest @ ..]) => {
                self.acl(&user, method, id, rest, &query, &json)
            }
            ("POST", ["channels", "stop"]) => {
                let before = self.channels.len();
                self.channels.retain(|one| {
                    one["id"] != json["id"] || one["resourceId"] != json["resourceId"]
                });
                if self.channels.len() == before {
                    return problem(404, "notFound");
                }
                (204, Value::Null)
            }
            ("POST", ["calendars", id, "events", "watch"]) => {
                self.counter += 1;
                let channel = json!({
                    "kind": "api#channel",
                    "id": json["id"],
                    "resourceId": format!("resource-{}", self.counter),
                    "token": json["token"],
                    "address": json["address"],
                    "calendar": id,
                    // A week by default, v3/reference/events/watch. The clock in these tests
                    // starts at 2027-01-01T12:00:00Z.
                    "expiration": (1_798_804_800_000_i64 + 604_800_000).to_string(),
                });
                self.channels.push(channel.clone());
                (200, channel)
            }
            (_, ["calendars", id, "events", rest @ ..]) => {
                self.events(&user, method, id, rest, &query, etag, &json)
            }
            _ => problem(404, "notFound"),
        }
    }

    // ----- Signing in ------------------------------------------------------------------------

    fn token(&mut self, body: &[u8]) -> Reply {
        let form: HashMap<String, String> =
            url::form_urlencoded::parse(body).into_owned().collect();
        self.token_requests.push(form.clone());
        let get = |name: &str| form.get(name).cloned().unwrap_or_default();
        let refused = |error: &str| (400, json!({ "error": error, "error_description": "No." }));
        if get("client_id") != CLIENT_ID {
            return (401, json!({ "error": "invalid_client" }));
        }
        self.counter += 1;
        let access = format!("ya29.secret-access-{}", self.counter);
        match get("grant_type").as_str() {
            "authorization_code" => {
                // A code works once.
                let Some(code) = self.codes.remove(&get("code")) else {
                    return refused("invalid_grant");
                };
                let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(get("code_verifier")));
                if challenge != code.challenge || get("redirect_uri") != code.redirect {
                    return refused("invalid_grant");
                }
                let refresh = format!("1//secret-refresh-{}", self.counter);
                self.refresh.insert(refresh.clone(), code.user.clone());
                self.access.insert(access.clone(), code.user.clone());
                let claims = json!({
                    "iss": "https://accounts.google.com",
                    "aud": CLIENT_ID,
                    "sub": code.user,
                    "email": self.users[&code.user].email,
                    "exp": 4_000_000_000_i64,
                });
                let part = |value: &str| URL_SAFE_NO_PAD.encode(value);
                let id_token = format!("{}.{}.sig", part("{}"), part(&claims.to_string()));
                (
                    200,
                    json!({
                        "access_token": access,
                        "expires_in": 3599,
                        "refresh_token": refresh,
                        "scope": code.scopes,
                        "token_type": "Bearer",
                        "id_token": id_token,
                    }),
                )
            }
            "refresh_token" => {
                let Some(user) = self.refresh.get(&get("refresh_token")).cloned() else {
                    return refused("invalid_grant");
                };
                self.access.insert(access.clone(), user);
                let answer = json!({
                    "access_token": access,
                    "expires_in": 3599,
                    "token_type": "Bearer",
                });
                (200, answer)
            }
            _ => refused("unsupported_grant_type"),
        }
    }

    // ----- Calendars -------------------------------------------------------------------------

    fn put_entry(&mut self, user: &str, id: &str, mut entry: Value) {
        self.revision += 1;
        entry["etag"] = json!(format!("\"{}\"", self.revision));
        let key = (user.to_string(), id.to_string());
        self.list_revisions.insert(key, self.revision);
        let user = self.users.get_mut(user).unwrap();
        user.list.insert(id.to_string(), entry);
    }

    fn role(&self, user: &str, calendar: &str) -> String {
        let entry = self.users[user].list.get(calendar);
        entry
            .filter(|_| self.calendars.contains_key(calendar))
            .and_then(|entry| entry["accessRole"].as_str())
            .unwrap_or_default()
            .to_string()
    }

    /// Cuts a listing into pages. Only the last one has a sync token,
    /// v3/reference/events/list.
    fn page(&self, items: Vec<Value>, query: &HashMap<String, String>) -> Value {
        let from: usize = query
            .get("pageToken")
            .map_or(0, |token| token.parse().unwrap());
        let to = (from + self.page_size).min(items.len());
        let mut answer = json!({ "items": items[from..to] });
        if to < items.len() {
            answer["nextPageToken"] = json!(to.to_string());
        } else {
            answer["nextSyncToken"] = json!(format!("sync-{}", self.revision));
        }
        answer
    }

    fn since(&self, query: &HashMap<String, String>) -> Result<Option<u64>, Reply> {
        let Some(token) = query.get("syncToken") else {
            return Ok(None);
        };
        // What can't go together with a sync token, v3/reference/events/list.
        let forbidden = [
            "iCalUID",
            "orderBy",
            "q",
            "timeMin",
            "timeMax",
            "updatedMin",
            "privateExtendedProperty",
            "sharedExtendedProperty",
        ];
        if forbidden.iter().any(|name| query.contains_key(*name)) {
            return Err(problem(400, "invalid"));
        }
        let since: u64 = token.trim_start_matches("sync-").parse().unwrap();
        if since < self.oldest {
            return Err(problem(410, "fullSyncRequired"));
        }
        Ok(Some(since))
    }

    fn calendar_list(&self, user: &str, query: &HashMap<String, String>) -> Reply {
        let since = match self.since(query) {
            Ok(since) => since,
            Err(reply) => return reply,
        };
        let list = &self.users[user].list;
        let items = list
            .iter()
            .filter(|(id, entry)| match since {
                // Deleted and hidden entries are always in an incremental result,
                // v3/reference/calendarList/list.
                Some(since) => self.list_revisions[&(user.to_string(), (*id).clone())] > since,
                None => {
                    entry["deleted"] != true
                        && (entry["hidden"] != true
                            || query.get("showHidden").is_some_and(|show| show == "true"))
                }
            })
            .map(|(_, entry)| entry.clone())
            .collect();
        (200, self.page(items, query))
    }

    fn patch_entry(
        &mut self,
        user: &str,
        id: &str,
        query: &HashMap<String, String>,
        body: &Value,
    ) -> Reply {
        let Some(mut entry) = self.users[user].list.get(id).cloned() else {
            return problem(404, "notFound");
        };
        // Colors need `colorRgbFormat=true` and come in pairs, v3/reference/calendarList.
        let rgb = query.get("colorRgbFormat").is_some_and(|on| on == "true");
        if !body["backgroundColor"].is_null() && (!rgb || body["foregroundColor"].is_null()) {
            return problem(400, "invalid");
        }
        merge(&mut entry, body);
        // "The attribute is only returned when the calendar is hidden."
        if entry["hidden"] == false {
            entry.as_object_mut().unwrap().remove("hidden");
        }
        self.put_entry(user, id, entry.clone());
        (200, entry)
    }

    fn create_calendar(&mut self, user: &str, body: &Value) -> Reply {
        if !body["summary"].is_string() {
            return problem(400, "required");
        }
        self.counter += 1;
        let id = format!("made-{}@group.calendar.google.com", self.counter);
        let mut resource = body.clone();
        resource["id"] = json!(id);
        let email = &self.users[user].email;
        let owner = json!({
            "id": format!("user:{email}"),
            "role": "owner",
            "scope": { "type": "user", "value": email },
        });
        self.calendars.insert(
            id.clone(),
            CalendarData {
                resource: resource.clone(),
                events: BTreeMap::new(),
                revisions: HashMap::new(),
                acl: vec![owner],
            },
        );
        // Assumed: a new calendar is on its creator's list at once.
        let mut entry = resource.clone();
        merge(
            &mut entry,
            &json!({ "accessRole": "owner", "selected": true, "backgroundColor": "#9fe1e7" }),
        );
        self.put_entry(user, &id, entry);
        (200, resource)
    }

    fn acl(
        &mut self,
        user: &str,
        method: &str,
        calendar: &str,
        rest: &[&str],
        query: &HashMap<String, String>,
        body: &Value,
    ) -> Reply {
        // Only owners can see and change access, v3/reference/acl.
        if self.role(user, calendar) != "owner" {
            return problem(403, "forbidden");
        }
        let roles = [
            "none",
            "freeBusyReader",
            "reader",
            "writerWithoutPrivateAccess",
            "writer",
            "owner",
        ];
        let rules = self.calendars[calendar].acl.clone();
        if (method, rest) == ("GET", &[]) {
            return (200, self.page(rules, query));
        }
        let data = self.calendars.get_mut(calendar).unwrap();
        match (method, rest) {
            ("POST", []) => {
                if !roles.iter().any(|role| body["role"] == *role) {
                    return problem(400, "invalid");
                }
                // Assumed: the ID is the scope's type and value.
                let kind = body["scope"]["type"].as_str().unwrap();
                let id = match body["scope"]["value"].as_str() {
                    Some(value) => format!("{kind}:{value}"),
                    None => kind.to_string(),
                };
                let mut rule = body.clone();
                rule["id"] = json!(id);
                data.acl.retain(|one| one["id"] != rule["id"]);
                data.acl.push(rule.clone());
                (200, rule)
            }
            ("PATCH", [id]) => match data.acl.iter_mut().find(|one| one["id"] == *id) {
                Some(rule) => {
                    merge(rule, body);
                    (200, rule.clone())
                }
                None => problem(404, "notFound"),
            },
            ("DELETE", [id]) => {
                data.acl.retain(|one| one["id"] != *id);
                (204, Value::Null)
            }
            _ => problem(404, "notFound"),
        }
    }

    // ----- Events ----------------------------------------------------------------------------

    fn store(&mut self, calendar: &str, mut event: Value) -> Value {
        self.revision += 1;
        let id = event["id"].as_str().unwrap().to_string();
        event["etag"] = json!(format!("\"{}\"", self.revision));
        if event["status"].is_null() {
            event["status"] = json!("confirmed");
        }
        if event["iCalUID"].is_null() && event["recurringEventId"].is_null() {
            event["iCalUID"] = json!(format!("{id}@google.com"));
        }
        let data = self.calendars.get_mut(calendar).unwrap();
        data.revisions.insert(id.clone(), self.revision);
        data.events.insert(id, event.clone());
        event
    }

    #[allow(clippy::too_many_arguments)]
    fn events(
        &mut self,
        user: &str,
        method: &str,
        calendar: &str,
        rest: &[&str],
        query: &HashMap<String, String>,
        etag: Option<&str>,
        body: &Value,
    ) -> Reply {
        let role = self.role(user, calendar);
        if role.is_empty() {
            return problem(404, "notFound");
        }
        if method != "GET" && !role.starts_with("writer") && role != "owner" {
            return problem(403, "forbidden");
        }
        if method != "GET" && !query.contains_key("sendUpdates") {
            // Not Google's rule: its default depends on the guests, so Daze has to choose.
            return problem(400, "required");
        }
        match (method, rest) {
            ("GET", []) => {
                let since = match self.since(query) {
                    Ok(since) => since,
                    Err(reply) => return reply,
                };
                let data = &self.calendars[calendar];
                let items = data
                    .events
                    .iter()
                    .filter(|(id, event)| match since {
                        Some(since) => data.revisions[*id] > since,
                        // Cancelled occurrences are listed even without showDeleted,
                        // v3/reference/events/list.
                        None => {
                            event["status"] != "cancelled" || event["recurringEventId"].is_string()
                        }
                    })
                    .map(|(_, event)| event.clone())
                    .collect();
                (200, self.page(items, query))
            }
            ("POST", []) => {
                let mut body = body.clone();
                body["creator"] = json!({ "email": self.users[user].email });
                self.insert(calendar, query, &body)
            }
            ("GET", [id]) => match self.find(calendar, id) {
                Some(event) => (200, event),
                None => problem(404, "notFound"),
            },
            ("GET", [id, "instances"]) => {
                let items = self.instances(calendar, id);
                (200, self.page(items, query))
            }
            ("PATCH", [id]) => self.patch(calendar, id, query, etag, body),
            ("DELETE", [id]) => {
                match self.find(calendar, id) {
                    None => return problem(404, "notFound"),
                    // `guides/errors` lists "deleted" under 410.
                    Some(event) if event["status"] == "cancelled" => {
                        return problem(410, "deleted");
                    }
                    Some(_) => {}
                }
                self.store(calendar, json!({ "id": id, "status": "cancelled" }));
                self.drop_exceptions(calendar, id);
                (204, Value::Null)
            }
            ("POST", [id, "move"]) => {
                let to = query["destination"].clone();
                let event = self.find(calendar, id);
                let Some(mut event) = event.filter(|event| event["status"] != "cancelled") else {
                    return problem(404, "notFound");
                };
                // "Only default events can be moved", v3/reference/events/move.
                if !matches!(event["eventType"].as_str(), None | Some("default")) {
                    return problem(400, "eventTypeRestriction");
                }
                // Assumed: the ID stays, and exceptions move with their series.
                event["organizer"] = json!({ "email": to, "self": true });
                for exception in self.exceptions(calendar, id) {
                    let id = exception["id"].clone();
                    self.store(calendar, json!({ "id": id, "status": "cancelled" }));
                    self.store(&to, exception);
                }
                self.store(calendar, json!({ "id": id, "status": "cancelled" }));
                (200, self.store(&to, event))
            }
            _ => problem(404, "notFound"),
        }
    }

    fn exceptions(&self, calendar: &str, series: &str) -> Vec<Value> {
        let events = self.calendars[calendar].events.values();
        events
            .filter(|event| event["recurringEventId"] == *series)
            .cloned()
            .collect()
    }

    fn drop_exceptions(&mut self, calendar: &str, series: &str) {
        for exception in self.exceptions(calendar, series) {
            let id = exception["id"].clone();
            self.store(calendar, json!({ "id": id, "status": "cancelled" }));
        }
    }

    /// What v3/reference/events says about the fields of a request.
    fn is_valid(event: &Value) -> bool {
        let moment = |moment: &Value| {
            let timed = moment["dateTime"].as_str().is_some_and(|text| {
                // An offset is required unless there is a time zone.
                text.parse::<Timestamp>().is_ok() || moment["timeZone"].is_string()
            });
            timed != moment["date"].is_string()
        };
        let overrides = event["reminders"]["overrides"].as_array();
        let reminders = overrides.is_none_or(|list| {
            // "The maximum number of override reminders is 5."
            list.len() <= 5
                && event["reminders"]["useDefault"] != true
                && list.iter().all(|one| {
                    one["minutes"].as_u64().is_some_and(|n| n <= 40_320)
                        && matches!(one["method"].as_str(), Some("popup" | "email"))
                })
        });
        let zoned = !event["recurrence"].is_array()
            || event["start"]["date"].is_string()
            || event["start"]["timeZone"].is_string();
        moment(&event["start"]) && moment(&event["end"]) && reminders && zoned
    }

    fn insert(&mut self, calendar: &str, query: &HashMap<String, String>, body: &Value) -> Reply {
        let id = body["id"].as_str().unwrap_or_default().to_string();
        // 5 to 1024 characters of base32hex, and not together with an iCalUID,
        // v3/reference/events/insert.
        let known = |b: u8| b.is_ascii_digit() || (b'a'..=b'v').contains(&b);
        if !(5..=1024).contains(&id.len())
            || !id.bytes().all(known)
            || !body["iCalUID"].is_null()
            || !Self::is_valid(body)
        {
            return problem(400, "invalid");
        }
        if self.calendars[calendar].events.contains_key(&id) {
            return problem(409, "duplicate");
        }
        if Self::is_unsupported(query, body) {
            return problem(400, "invalid");
        }
        let mut event = json!({});
        merge(&mut event, body);
        self.finish_meeting(&mut event, query);
        (200, self.store(calendar, event))
    }

    /// Rejects attachment writes missing `supportsAttachments=true`, exceeding 25 items, or
    /// missing `fileUrl` (v3/reference/events).
    fn is_unsupported(query: &HashMap<String, String>, body: &Value) -> bool {
        body["attachments"].as_array().is_some_and(|list| {
            query.get("supportsAttachments").map(String::as_str) != Some("true")
                || list.len() > 25
                || list.iter().any(|one| !one["fileUrl"].is_string())
        })
    }

    /// Conference data is ignored without `conferenceDataVersion=1`,
    /// v3/reference/events/insert.
    fn finish_meeting(&mut self, event: &mut Value, query: &HashMap<String, String>) {
        let request = event["conferenceData"]["createRequest"].clone();
        let supported = query
            .get("conferenceDataVersion")
            .is_some_and(|version| version == "1");
        if !request.is_object() || event["hangoutLink"].is_string() || !supported {
            return;
        }
        // The same request gives the same meeting.
        let name = request["requestId"].as_str().unwrap();
        let link = format!("https://meet.google.com/{name}");
        event["hangoutLink"] = json!(link);
        event["conferenceData"] = json!({
            "conferenceId": name,
            "createRequest": { "requestId": name, "status": { "statusCode": "success" } },
            "conferenceSolution": { "name": "Google Meet", "key": { "type": "hangoutsMeet" } },
            "entryPoints": [{ "entryPointType": "video", "uri": link }],
        });
    }

    fn patch(
        &mut self,
        calendar: &str,
        id: &str,
        query: &HashMap<String, String>,
        etag: Option<&str>,
        body: &Value,
    ) -> Reply {
        let Some(mut event) = self.find(calendar, id) else {
            return problem(404, "notFound");
        };
        // `guides/version-resources`
        if etag.is_some_and(|etag| event["etag"] != etag) {
            return problem(412, "conditionNotMet");
        }
        if Self::is_unsupported(query, body) {
            return problem(400, "invalid");
        }
        let before = event.clone();
        let mut body = body.clone();
        // "When updating an event, this can be used to only update the participant's
        // response", v3/reference/events under attendeesOmitted.
        if body["attendeesOmitted"] == true {
            let own = body["attendees"][0].clone();
            let mut attendees = event["attendees"].clone();
            for one in attendees.as_array_mut().unwrap() {
                if one["self"] == true && one["email"] == own["email"] {
                    *one = own.clone();
                }
            }
            body.as_object_mut().unwrap().remove("attendeesOmitted");
            body["attendees"] = attendees;
        }
        merge(&mut event, &body);
        if event["status"] != "cancelled" && !Self::is_valid(&event) {
            return problem(400, "invalid");
        }
        self.finish_meeting(&mut event, query);
        let same_times = ["start", "end", "recurrence"]
            .iter()
            .all(|field| event[*field] == before[*field]);
        // Assumed: a series whose time or rule changes loses the occurrences that were
        // changed on their own.
        if !same_times && event["recurringEventId"].is_null() {
            self.drop_exceptions(calendar, id);
        }
        (200, self.store(calendar, event))
    }

    /// An event, or an occurrence of a series that nothing is stored for yet.
    fn find(&self, calendar: &str, id: &str) -> Option<Value> {
        let events = &self.calendars[calendar].events;
        let stored = events.get(id);
        // The rule can have the occurrence again after its exception was dropped.
        if let Some(event) = stored.filter(|event| event["status"] != "cancelled") {
            return Some(event.clone());
        }
        let instance = id.split_once('_').and_then(|(series, _)| {
            self.instances(calendar, series)
                .into_iter()
                .find(|instance| instance["id"] == id)
        });
        instance.or_else(|| stored.cloned())
    }

    fn instances(&self, calendar: &str, series: &str) -> Vec<Value> {
        let Some(resource) = self.calendars[calendar].events.get(series) else {
            return Vec::new();
        };
        if resource["status"] == "cancelled" || !resource["recurrence"].is_array() {
            return Vec::new();
        }
        let event = as_series(resource);
        let at = |text: &str| text.parse::<Timestamp>().unwrap();
        let window = Window::new(at("2020-01-01T00:00:00Z"), at("2031-01-01T00:00:00Z"));
        let occurrences = recur::expand(&event, &[], window, &TimeZone::UTC).unwrap();
        let exceptions = self.exceptions(calendar, series);
        occurrences
            .into_iter()
            .map(|occurrence| {
                // Assumed: this is what the IDs look like, as seen in practice.
                let id = if self.odd_instance_ids {
                    format!("{series}_R{}", occurrence.key)
                } else {
                    format!("{series}_{}", occurrence.key)
                };
                if let Some(own) = exceptions.iter().find(|one| one["id"] == *id) {
                    return own.clone();
                }
                let mut instance: Map<String, Value> = resource.as_object().unwrap().clone();
                instance.remove("recurrence");
                let mut instance = Value::Object(instance);
                let (start, end) = match occurrence.all_day {
                    Some(days) => (
                        json!({ "date": days.start.to_string() }),
                        json!({ "date": days.end.to_string() }),
                    ),
                    None => {
                        let zone = &resource["start"]["timeZone"];
                        (
                            json!({ "dateTime": occurrence.start.to_string(), "timeZone": zone }),
                            json!({ "dateTime": occurrence.end.to_string(), "timeZone": zone }),
                        )
                    }
                };
                instance["id"] = json!(id);
                instance["etag"] = json!(format!("{}-instance", resource["etag"]));
                instance["recurringEventId"] = json!(series);
                instance["originalStartTime"] = start.clone();
                instance["start"] = start;
                instance["end"] = end;
                instance
            })
            .collect()
    }
}

/// A series for `recur`, read with none of the mapping under test.
fn as_series(resource: &Value) -> Event {
    let moment = |value: &Value| {
        let zone = value["timeZone"].as_str().unwrap_or("America/New_York");
        let text = value["dateTime"].as_str().unwrap();
        let civil = match text.parse::<Timestamp>() {
            Ok(instant) => TimeZone::get(zone).unwrap().to_datetime(instant),
            Err(_) => text.parse().unwrap(),
        };
        (civil, Zone::named(zone))
    };
    let time = match resource["start"]["date"].as_str() {
        Some(start) => EventTime::AllDay {
            start: start.parse().unwrap(),
            end: resource["end"]["date"].as_str().unwrap().parse().unwrap(),
        },
        None => {
            let (start, start_zone) = moment(&resource["start"]);
            let (end, end_zone) = moment(&resource["end"]);
            EventTime::Timed {
                start,
                start_zone,
                end,
                end_zone,
            }
        }
    };
    let lines = resource["recurrence"].as_array().unwrap();
    let rules = lines
        .iter()
        .filter_map(|line| line.as_str()?.strip_prefix("RRULE:"))
        .map(str::to_string)
        .collect();
    let mut event = Event::new(CalendarId("fake".to_string()), "", time);
    event.recurrence = Some(Recurrence {
        rules,
        ..Recurrence::default()
    });
    event
}
