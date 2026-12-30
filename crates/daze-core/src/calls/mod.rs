//! Video calls: finding the link that joins an event's call, naming the service, and
//! building the link that opens the call in the service's own app.
//!
//! What each service's links look like is data, in [`services`]. Event text comes from other
//! people, so a link is only ever recognized after parsing, and an app link is assembled from
//! checked parts rather than copied.

mod app_link;
mod gateways;
mod services;

use url::Url;

use crate::engine::web_url;
use crate::model::Conference;
pub use app_link::{AppPlatform, app_link};
pub use services::Service;
use services::{Confidence, SERVICES};

const MAX_SCANNED_BYTES: usize = 64 * 1024;
const MAX_URL_BYTES: usize = 4 * 1024;

/// Finds the link that joins an event's call.
///
/// The location is searched first, then the URL, then the notes, since notes may mention
/// other calls. A link that surely joins a call beats one that only looks like it, wherever
/// each is found, and a link to a place that merely can hold a call (a Miro board, a Discord
/// channel) counts only as the location or URL. Links a mail gateway has wrapped are
/// unwrapped. The result is always `https`.
pub fn detect_conference(
    location: Option<&str>,
    notes: Option<&str>,
    url: Option<&str>,
) -> Option<Conference> {
    let mut best: Option<(Confidence, Conference)> = None;
    for (text, is_notes) in [(location, false), (url, false), (notes, true)] {
        for (confidence, conference) in text.into_iter().flat_map(links_in) {
            if is_notes && confidence == Confidence::Place {
                continue;
            }
            if confidence == Confidence::Call {
                return Some(conference);
            }
            if best.as_ref().is_none_or(|(found, _)| confidence < *found) {
                best = Some((confidence, conference));
            }
        }
    }
    best.map(|(_, conference)| conference)
}

/// The call at a link that is already known to join one, such as one an alert carries. The
/// link still comes from an event, so it must be a web link, but it can be to a service Daze
/// doesn't know.
pub fn conference_at(address: &str) -> Option<Conference> {
    let url = web_url(address).filter(|url| url.len() <= MAX_URL_BYTES)?;
    Some(Conference {
        url: url.to_string(),
        label: service_of(url).map(|service| service.name.to_string()),
    })
}

/// The service a call link belongs to, or `None` for a link Daze doesn't know.
pub fn service_of(address: &str) -> Option<&'static Service> {
    Some(services::recognize(&Url::parse(address).ok()?)?.0)
}

/// Every service Daze knows, in the order to list them.
pub fn all_services() -> &'static [Service] {
    SERVICES
}

fn links_in(text: &str) -> impl Iterator<Item = (Confidence, Conference)> {
    text[..text.floor_char_boundary(MAX_SCANNED_BYTES)]
        .split(|c: char| c.is_whitespace() || c.is_control() || "<>\"'()[]{}|\\".contains(c))
        .filter(|word| word.len() <= MAX_URL_BYTES && word.contains('.') && word.contains('/'))
        .filter_map(link_in_word)
}

fn link_in_word(word: &str) -> Option<(Confidence, Conference)> {
    let word = word.trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_']);
    // Notes are often HTML, where an ampersand is written as an entity.
    let word = word.replace("&amp;", "&");
    let lower = word.to_ascii_lowercase();
    let start = [lower.find("https://"), lower.find("http://")]
        .into_iter()
        .flatten()
        .min();
    let address = match start {
        Some(start) => word[start..].to_string(),
        None => format!("https://{word}"),
    };
    let mut url = gateways::unwrap(Url::parse(&address).ok()?);
    let (service, confidence) = services::recognize(&url)?;
    // Every service listed serves HTTPS, and some old invitations say http.
    let _ = url.set_scheme("https");
    let conference = Conference {
        url: url.to_string(),
        label: Some(service.name.to_string()),
    };
    Some((confidence, conference))
}

#[cfg(test)]
mod tests;
