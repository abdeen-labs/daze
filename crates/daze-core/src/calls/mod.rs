//! Conference call link detection, service identification, and native app deep-link generation.
//!
//! Service URL patterns are defined in [`services`]. Because event text is untrusted, links are
//! recognized only after URL parsing and app links are reconstructed from validated components
//! rather than copied verbatim.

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

/// Extracts the join link for an event's conference call.
///
/// Searches `location`, then `url`, then `notes` (since notes often mention unrelated calls).
/// Higher-confidence call links take precedence over lower-confidence ones regardless of field;
/// general collaboration links (e.g., Miro boards, Discord channels) match only in `location` or
/// `url`. Mail-gateway wrappers are unwrapped and the returned URL is always `https`.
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

/// Wraps an already-known conference URL (such as one from an alert). Must be a valid web URL,
/// though the service need not be recognized.
pub fn conference_at(address: &str) -> Option<Conference> {
    let url = web_url(address).filter(|url| url.len() <= MAX_URL_BYTES)?;
    Some(Conference {
        url: url.to_string(),
        label: service_of(url).map(|service| service.name.to_string()),
    })
}

/// Returns the recognized calling service for `address`, or `None` if unrecognized.
pub fn service_of(address: &str) -> Option<&'static Service> {
    Some(services::recognize(&Url::parse(address).ok()?)?.0)
}

/// Returns all known calling services in display order.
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
    // Notes often contain HTML-escaped ampersands.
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
    // All listed services support HTTPS; upgrade legacy http invitations.
    let _ = url.set_scheme("https");
    let conference = Conference {
        url: url.to_string(),
        label: Some(service.name.to_string()),
    };
    Some((confidence, conference))
}

#[cfg(test)]
mod tests;
