//! Signing in: OAuth 2.0 for installed apps, with PKCE.
//!
//! 1. [`Auth::begin`] makes the address of Google's sign-in page, which the app opens in the
//!    system browser. Google refuses to sign anyone in inside an embedded one.
//! 2. Google sends the browser to an address whose scheme is the client ID backwards. The app
//!    has registered that scheme, receives the address and passes it to [`Auth::complete`].
//! 3. The code in it is exchanged for tokens. Only this process can do that, because only it
//!    has the verifier the sign-in started with.
//!
//! The refresh token, and whose account it is, go to the secret store. The access token that
//! it buys for an hour stays in memory. Neither logs nor errors ever contain a token, a code,
//! a verifier, or the redirect that carries a code.
//!
//! https://developers.google.com/identity/protocols/oauth2/native-app

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{SignedDuration, Timestamp};
use reqwest::{Method, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::http::{ApiError, ApiResult, Body, Http};
use crate::engine::Clock;
use crate::error::{Error, Result};
use crate::model::{Account, AccountId, SourceKind};
use crate::platform::{SecretStore, google_login_key};
use crate::store::Store;

pub const EVENTS_SCOPE: &str = "https://www.googleapis.com/auth/calendar.events";
pub const CALENDAR_LIST_SCOPE: &str = "https://www.googleapis.com/auth/calendar.calendarlist";
pub const CALENDARS_SCOPE: &str = "https://www.googleapis.com/auth/calendar.calendars";
pub const SHARING_SCOPE: &str = "https://www.googleapis.com/auth/calendar.acls";

/// The narrowest set that covers what Daze does:
///
/// - `openid` and `email` say which account this is. `sub` is the only thing about an account
///   that never changes.
/// - `calendar.events`: events on every calendar the user can open. `calendar.events.owned`
///   would leave out calendars that others share with them.
/// - `calendar.calendarlist`: the list, its colors and hidden flags, unsubscribing, and the
///   palette of event colors.
/// - `calendar.calendars`: creating, renaming and deleting calendars.
/// - `calendar.acls`: sharing.
///
/// The one `calendar` scope covers all of these and more. Settings aren't read, so their
/// scope isn't asked for.
pub const SCOPES: [&str; 6] = [
    "openid",
    "email",
    EVENTS_SCOPE,
    CALENDAR_LIST_SCOPE,
    CALENDARS_SCOPE,
    SHARING_SCOPE,
];

const CLIENT_ID_SUFFIX: &str = ".apps.googleusercontent.com";
const REDIRECT_PATH: &str = "/oauth2redirect";

/// How long the user has to finish signing in.
const SIGN_IN_TIME: SignedDuration = SignedDuration::from_mins(30);
/// Sign-ins under way at once. An abandoned one is only forgotten, so there can be several.
const MOST_PENDING: usize = 8;
/// An access token is replaced this long before it expires, so that it lasts for the request.
const EARLY: SignedDuration = SignedDuration::from_mins(2);

/// What the app needs to start a sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInRequest {
    /// To open in the system browser.
    pub url: String,
    /// The scheme of the address that Google sends the browser to at the end.
    pub callback_scheme: String,
}

struct Pending {
    state: String,
    verifier: String,
    client_id: String,
    since: Timestamp,
}

/// What the secret store holds for an account. No `Debug`, because of the token.
#[derive(Clone, Serialize, Deserialize)]
struct Login {
    /// `None` once Google has refused it.
    refresh_token: Option<String>,
    sub: String,
    email: Option<String>,
}

struct Access {
    token: String,
    until: Timestamp,
}

type AccessSlot = Arc<tokio::sync::Mutex<Option<Access>>>;

pub struct Auth {
    http: Arc<Http>,
    store: Arc<Store>,
    secrets: Arc<dyn SecretStore>,
    clock: Clock,
    client_id: RwLock<Option<String>>,
    pending: Mutex<Vec<Pending>>,
    access: Mutex<HashMap<AccountId, AccessSlot>>,
    /// So that showing the sidebar doesn't ask the Keychain each time.
    emails: Mutex<HashMap<AccountId, Option<String>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn invalid(message: &str) -> Error {
    Error::InvalidData(message.to_string())
}

pub(super) fn random(bytes: usize) -> Result<String> {
    let mut random = vec![0; bytes];
    getrandom::fill(&mut random).map_err(|e| Error::Other(format!("no random numbers: {e}")))?;
    Ok(URL_SAFE_NO_PAD.encode(random))
}

/// The client ID backwards: `123-abc.apps.googleusercontent.com` becomes
/// `com.googleusercontent.apps.123-abc`.
fn callback_scheme(client_id: &str) -> Result<String> {
    let id = client_id
        .strip_suffix(CLIENT_ID_SUFFIX)
        .filter(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        .ok_or_else(|| invalid("this isn't a Google client ID for an installed app"))?;
    Ok(format!("com.googleusercontent.apps.{id}"))
}

impl Auth {
    pub fn new(
        http: Arc<Http>,
        store: Arc<Store>,
        secrets: Arc<dyn SecretStore>,
        clock: Clock,
    ) -> Self {
        Self {
            http,
            store,
            secrets,
            clock,
            client_id: RwLock::default(),
            pending: Mutex::default(),
            access: Mutex::default(),
            emails: Mutex::default(),
        }
    }

    pub fn set_client_id(&self, client_id: &str) -> Result<()> {
        callback_scheme(client_id)?;
        *self
            .client_id
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(client_id.to_string());
        Ok(())
    }

    fn client_id(&self) -> Result<String> {
        self.client_id
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| invalid("Google sign-in isn't set up in this copy of Daze"))
    }

    /// Starts a sign-in. `account` is one that needs it again, to save the user from choosing.
    pub fn begin(&self, account: Option<&AccountId>) -> Result<SignInRequest> {
        let client_id = self.client_id()?;
        let scheme = callback_scheme(&client_id)?;
        let now = (self.clock)();
        // 32 random bytes give 43 characters, the least that is allowed.
        let (state, verifier) = (random(32)?, random(32)?);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let mut url = Url::parse(&self.http.endpoints.authorize)
            .map_err(|_| Error::Other("the sign-in address is wrong".to_string()))?;
        url.query_pairs_mut()
            .append_pair("client_id", &client_id)
            .append_pair("redirect_uri", &format!("{scheme}:{REDIRECT_PATH}"))
            .append_pair("response_type", "code")
            .append_pair("scope", &SCOPES.join(" "))
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &state);
        match account {
            Some(id) => {
                // `sub` rather than the address, so that no address is put in a URL.
                if let Some(login) = self.login(id)? {
                    url.query_pairs_mut().append_pair("login_hint", &login.sub);
                }
            }
            // Someone who adds a second account is signed in to the first in the browser.
            None => {
                url.query_pairs_mut()
                    .append_pair("prompt", "select_account");
            }
        }
        let mut pending = lock(&self.pending);
        pending.retain(|one| one.since.duration_until(now) < SIGN_IN_TIME);
        if pending.len() >= MOST_PENDING {
            pending.remove(0);
        }
        pending.push(Pending {
            state,
            verifier,
            client_id,
            since: now,
        });
        Ok(SignInRequest {
            url: url.into(),
            callback_scheme: scheme,
        })
    }

    /// Ends the sign-in that `redirect` belongs to, and stores the account.
    pub async fn complete(&self, redirect: &str) -> ApiResult<Account> {
        let (code, pending) = self.read_redirect(redirect)?;
        let redirect_uri = format!("{}:{REDIRECT_PATH}", callback_scheme(&pending.client_id)?);
        // Without a secret: clients for Apple's platforms have none.
        let answer = self
            .token_request(&[
                ("client_id", &pending.client_id),
                ("code", &code),
                ("code_verifier", &pending.verifier),
                ("grant_type", "authorization_code"),
                ("redirect_uri", &redirect_uri),
            ])
            .await
            .map_err(|error| match error {
                // The code was used already or is too old. There is no account to sign in to
                // again yet, so the usual sentence would make no sense.
                ApiError::SignIn => {
                    ApiError::Local(invalid("this sign-in is no longer valid; start again"))
                }
                error => error,
            })?;
        let granted: Vec<String> = answer["scope"]
            .as_str()
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        // The user can untick single permissions on Google's page.
        let has = |scope: &str| granted.iter().any(|one| one == scope);
        if !has(EVENTS_SCOPE) || !has(CALENDAR_LIST_SCOPE) {
            return Err(invalid(
                "Daze needs permission to see your calendars and to change their events; sign in \
                 again and leave both selected",
            )
            .into());
        }
        let now = (self.clock)();
        let (sub, email) =
            identity(&answer["id_token"], &pending.client_id, now).ok_or(ApiError::Unexpected)?;
        let refresh_token = answer["refresh_token"]
            .as_str()
            .ok_or(ApiError::Unexpected)?;
        let access = access(&answer, now).ok_or(ApiError::Unexpected)?;
        let id = AccountId::for_provider("google", &sub);
        self.save_login(
            &id,
            &Login {
                refresh_token: Some(refresh_token.to_string()),
                sub,
                email,
            },
        )?;
        let mut account = self
            .store
            .account(&id)?
            .unwrap_or_else(|| Account::new(id.clone(), SourceKind::Google));
        account.needs_sign_in = false;
        account.granted = granted;
        account.last_error = None;
        self.store.upsert_account(&account)?;
        *self.slot(&id).lock().await = Some(access);
        Ok(account)
    }

    /// Checks that the redirect ends a sign-in begun here, and takes the code out of it.
    fn read_redirect(&self, redirect: &str) -> Result<(String, Pending)> {
        let unknown = || invalid("this isn't the end of a sign-in that Daze started; start again");
        let url = Url::parse(redirect).map_err(|_| unknown())?;
        let parameter = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
        };
        // The state comes first. Without the right one, nothing else in here was asked for,
        // and a stranger's page must not be able to end the user's own sign-in either.
        let state = parameter("state").ok_or_else(unknown)?;
        let now = (self.clock)();
        let pending = {
            let mut all = lock(&self.pending);
            all.retain(|one| one.since.duration_until(now) < SIGN_IN_TIME);
            let at = all
                .iter()
                .position(|one| one.state == state)
                .ok_or_else(unknown)?;
            if url.scheme() != callback_scheme(&all[at].client_id)? || url.path() != REDIRECT_PATH {
                return Err(unknown());
            }
            all.remove(at)
        };
        if let Some(error) = parameter("error") {
            return Err(invalid(match error.as_str() {
                "access_denied" => "sign-in was canceled",
                "admin_policy_enforced" => {
                    "this account's administrator doesn't allow Daze to use its calendars"
                }
                "org_internal" => "this Google account isn't allowed to use this copy of Daze",
                _ => "Google refused the sign-in; start again",
            }));
        }
        let code = parameter("code").ok_or_else(unknown)?;
        Ok((code, pending))
    }

    async fn token_request(&self, form: &[(&str, &str)]) -> ApiResult<Value> {
        let url = Url::parse(&self.http.endpoints.token).map_err(|_| ApiError::Unexpected)?;
        let answer = self
            .http
            .send(Method::POST, url, None, None, Body::Form(form))
            .await?;
        if answer.status == 200 {
            return Ok(answer.json);
        }
        // Not the Calendar API's shape: `error` is a word (RFC 6749, section 5.2).
        Err(match (answer.status, answer.json["error"].as_str()) {
            (429, _) => ApiError::Busy(None),
            (500..=599, _) => ApiError::Server,
            (_, Some("invalid_grant")) => ApiError::SignIn,
            (_, Some("invalid_client" | "unauthorized_client" | "deleted_client")) => {
                ApiError::Client
            }
            _ => ApiError::Unexpected,
        })
    }

    /// A token for the API, bought anew when the last one is about to expire. Everyone who
    /// needs one at the same time waits for a single request.
    pub async fn access_token(&self, id: &AccountId) -> ApiResult<String> {
        let slot = self.slot(id);
        let mut access_now = slot.lock().await;
        let now = (self.clock)();
        // Read under the lock: the one before may have learned that the login is dead.
        let account = self.store.account(id)?.ok_or(ApiError::SignIn)?;
        if account.needs_sign_in {
            return Err(ApiError::SignIn);
        }
        if let Some(access) = &*access_now
            && now.duration_until(access.until) > EARLY
        {
            return Ok(access.token.clone());
        }
        let login = self.login(id)?;
        let refresh_token = login.as_ref().and_then(|login| login.refresh_token.clone());
        let (Some(login), Some(refresh_token)) = (login, refresh_token) else {
            self.reject(id)?;
            return Err(ApiError::SignIn);
        };
        let answer = self
            .token_request(&[
                ("client_id", &self.client_id()?),
                ("grant_type", "refresh_token"),
                ("refresh_token", &refresh_token),
            ])
            .await;
        let answer = match answer {
            Ok(answer) => answer,
            Err(ApiError::SignIn) => {
                self.reject(id)?;
                return Err(ApiError::SignIn);
            }
            Err(error) => return Err(error),
        };
        if let Some(new) = answer["refresh_token"].as_str()
            && new != refresh_token
        {
            self.save_login(
                id,
                &Login {
                    refresh_token: Some(new.to_string()),
                    ..login
                },
            )?;
        }
        let access = access(&answer, now).ok_or(ApiError::Unexpected)?;
        let token = access.token.clone();
        *access_now = Some(access);
        Ok(token)
    }

    /// Google refused this access token. The next caller buys another, unless someone has.
    pub async fn forget_access_token(&self, id: &AccountId, refused: &str) {
        let slot = self.slot(id);
        let mut access = slot.lock().await;
        if access.as_ref().is_some_and(|now| now.token == refused) {
            *access = None;
        }
    }

    /// Notes that the user has to sign in again. Nothing else is touched.
    pub fn reject(&self, id: &AccountId) -> Result<()> {
        if let Some(login) = self.login(id)?
            && login.refresh_token.is_some()
        {
            // Who it is stays, to show the account and to offer it when signing in.
            self.save_login(
                id,
                &Login {
                    refresh_token: None,
                    ..login
                },
            )?;
        }
        log::warn!("account {id} has to sign in again");
        match self
            .store
            .update_account(id, |account| account.needs_sign_in = true)
        {
            Ok(_) | Err(Error::NotFound(_)) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Withdraws everything Google ever granted the app for this account, which signs the
    /// user's other devices out too: revoking "removes all OAuth 2.0 scopes previously granted
    /// to a project" (the page above).
    pub async fn revoke(&self, id: &AccountId) -> ApiResult<()> {
        let Some(token) = self.login(id)?.and_then(|login| login.refresh_token) else {
            return Ok(());
        };
        let url = Url::parse(&self.http.endpoints.revoke).map_err(|_| ApiError::Unexpected)?;
        // In the body, because addresses end up in logs along the way.
        let form = [("token", token.as_str())];
        let answer = self
            .http
            .send(Method::POST, url, None, None, Body::Form(&form))
            .await?;
        match answer.status {
            200 => Ok(()),
            // Already withdrawn, which is just as good.
            400 if answer.json["error"] == "invalid_token" => Ok(()),
            _ => answer.into_result().map(|_| ()),
        }
    }

    /// Removes what the secret store and memory hold.
    pub async fn forget(&self, id: &AccountId) -> Result<()> {
        self.secrets.delete(&google_login_key(id))?;
        *self.slot(id).lock().await = None;
        lock(&self.access).remove(id);
        lock(&self.emails).remove(id);
        Ok(())
    }

    /// The account's address, or `None` when it isn't known or the Keychain is locked.
    pub fn email(&self, id: &AccountId) -> Option<String> {
        if let Some(email) = lock(&self.emails).get(id) {
            return email.clone();
        }
        let email = self.login(id).ok()?.and_then(|login| login.email);
        lock(&self.emails).insert(id.clone(), email.clone());
        email
    }

    fn login(&self, id: &AccountId) -> Result<Option<Login>> {
        let stored = self.secrets.get(&google_login_key(id))?;
        // A damaged one is as good as none, and what is wrong with it could quote it.
        Ok(stored.and_then(|bytes| serde_json::from_slice(&bytes).ok()))
    }

    fn save_login(&self, id: &AccountId, login: &Login) -> Result<()> {
        let bytes = serde_json::to_vec(login)
            .map_err(|_| Error::Other("the login couldn't be written".to_string()))?;
        self.secrets.set(&google_login_key(id), &bytes)?;
        lock(&self.emails).insert(id.clone(), login.email.clone());
        Ok(())
    }

    fn slot(&self, id: &AccountId) -> AccessSlot {
        lock(&self.access).entry(id.clone()).or_default().clone()
    }
}

fn access(answer: &Value, now: Timestamp) -> Option<Access> {
    let seconds = answer["expires_in"].as_i64().unwrap_or(0).clamp(0, 86_400);
    Some(Access {
        token: answer["access_token"].as_str()?.to_string(),
        until: now.checked_add(SignedDuration::from_secs(seconds)).ok()?,
    })
}

/// Reads `sub` and `email` out of an ID token. Its signature isn't checked, which Google
/// allows for one that comes straight from its token endpoint over HTTPS.
/// https://developers.google.com/identity/openid-connect/openid-connect
fn identity(token: &Value, client_id: &str, now: Timestamp) -> Option<(String, Option<String>)> {
    let payload = token.as_str()?.split('.').nth(1)?;
    let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()?;
    let issuer = claims["iss"].as_str()?;
    if !matches!(issuer, "https://accounts.google.com" | "accounts.google.com")
        || claims["aud"].as_str() != Some(client_id)
        // An hour's grace for a clock that is wrong; the token is seconds old.
        || claims["exp"].as_i64()? + 3600 < now.as_second()
    {
        return None;
    }
    Some((
        claims["sub"]
            .as_str()
            .filter(|sub| !sub.is_empty())?
            .to_string(),
        claims["email"].as_str().map(str::to_string),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_callback_scheme_is_the_client_id_backwards() {
        assert_eq!(
            callback_scheme("123-abc.apps.googleusercontent.com").unwrap(),
            "com.googleusercontent.apps.123-abc"
        );
    }
}
