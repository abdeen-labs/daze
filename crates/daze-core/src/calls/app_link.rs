//! Builds native-app deep links for calling services.
//!
//! Services whose native apps handle universal web links directly do not need custom schemes.
//! For other services, deep links are constructed only when the scheme and parameters are known,
//! using validated and re-encoded URL components.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use url::Url;

use super::services;

/// Characters outside the RFC 3986 unreserved set.
const RESERVED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppPlatform {
    Mac,
    Phone,
}

impl AppPlatform {
    /// Target platform for this build.
    pub const CURRENT: Self = if cfg!(target_os = "ios") {
        Self::Phone
    } else {
        Self::Mac
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AppLink {
    Zoom,
    Teams,
    Slack,
    Signal,
    Jitsi,
    Tuple,
}

impl AppLink {
    pub(super) fn mac_scheme(self) -> &'static str {
        match self {
            Self::Zoom => "zoommtg",
            Self::Teams => "msteams",
            Self::Slack => "slack",
            Self::Signal => "sgnl",
            Self::Jitsi => "jitsi-meet",
            Self::Tuple => "tuple",
        }
    }
}

/// Returns the native-app deep link for `address` on `platform`, if one applies.
pub fn app_link(address: &str, platform: AppPlatform) -> Option<String> {
    let url = Url::parse(address).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let link = services::recognize(&url)?.0.app_link?;
    match (link, platform) {
        (AppLink::Zoom, AppPlatform::Mac) => zoom(&url, "zoommtg"),
        (AppLink::Zoom, AppPlatform::Phone) => zoom(&url, "zoomus"),
        (AppLink::Teams, _) => teams(&url),
        (AppLink::Slack, _) => slack(&url),
        (AppLink::Signal, AppPlatform::Mac) => signal(&url),
        (AppLink::Jitsi, AppPlatform::Mac) => jitsi(&url),
        (AppLink::Tuple, AppPlatform::Mac) => tuple(&url),
        // On iOS these apps either handle universal web links directly or have no native app.
        (AppLink::Signal | AppLink::Jitsi | AppLink::Tuple, AppPlatform::Phone) => None,
    }
}

/// Handles numeric Zoom meetings only; Zoom's URL scheme does not support personal room names or
/// webinar/registrant tokens.
fn zoom(url: &Url, scheme: &str) -> Option<String> {
    let host = url.host_str()?;
    let host = if host.ends_with("zoomgov.com") {
        "zoomgov.com"
    } else if host.ends_with("zoom.us") || host.ends_with("zoom.com") {
        "zoom.us"
    } else {
        return None;
    };
    let mut path = segments(url);
    let number = path.nth(1).filter(|_| url.path().starts_with("/j/"))?;
    if !(9..=12).contains(&number.len()) || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if path.next().is_some() || parameter(url, "tk").is_some() {
        return None;
    }
    let mut link = format!("{scheme}://{host}/join?action=join&confno={number}");
    if let Some(password) = parameter(url, "pwd") {
        link += "&pwd=";
        link += &encode(&password);
    }
    Some(link)
}

/// Rewrites consumer and commercial Teams URLs to the `msteams` scheme. Government clouds and
/// newer hosts stay as web links because scheme support is unverified.
fn teams(url: &Url) -> Option<String> {
    let host = url
        .host_str()
        .filter(|host| ["teams.microsoft.com", "teams.live.com"].contains(host))?;
    let mut link = format!("msteams://{host}");
    for segment in segments(url) {
        link.push('/');
        link += &encode(&percent_decode_str(segment).decode_utf8().ok()?);
    }
    let mut separator = '?';
    for name in ["context", "p"] {
        if let Some(value) = parameter(url, name) {
            link.push(separator);
            link += &format!("{name}={}", encode(&value));
            separator = '&';
        }
    }
    Some(link)
}

fn slack(url: &Url) -> Option<String> {
    let mut ids = segments(url).skip(1);
    let (team, channel) = (ids.next()?, ids.next()?);
    let is_id = |id: &str| id.bytes().all(|byte| byte.is_ascii_alphanumeric());
    (is_id(team) && is_id(channel)).then(|| format!("slack://join-huddle?team={team}&id={channel}"))
}

fn signal(url: &Url) -> Option<String> {
    let key = url.fragment()?.strip_prefix("key=")?;
    key.bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        .then(|| format!("sgnl://signal.link/call/#key={key}"))
}

/// Strips fragments because Jitsi applies fragment parameters to app settings.
fn jitsi(url: &Url) -> Option<String> {
    // JWT-protected rooms require the token, and passing it via custom scheme is undocumented.
    if parameter(url, "jwt").is_some() {
        return None;
    }
    let mut link = "jitsi-meet://meet.jit.si".to_string();
    for segment in segments(url) {
        link.push('/');
        link += &encode(&percent_decode_str(segment).decode_utf8().ok()?);
    }
    Some(link)
}

fn tuple(url: &Url) -> Option<String> {
    let mut link = "tuple://c".to_string();
    for segment in segments(url).skip(1) {
        link.push('/');
        link += &encode(&percent_decode_str(segment).decode_utf8().ok()?);
    }
    Some(link)
}

fn segments(url: &Url) -> impl Iterator<Item = &str> {
    url.path().split('/').filter(|segment| !segment.is_empty())
}

fn parameter(url: &Url, wanted: &str) -> Option<String> {
    url.query_pairs()
        .find(|(name, value)| name == wanted && !value.is_empty())
        .map(|(_, value)| value.into_owned())
}

fn encode(text: &str) -> String {
    utf8_percent_encode(text, RESERVED).to_string()
}
