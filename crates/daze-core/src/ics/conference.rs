//! The call link a feed gives in a property of its own, which needs no guessing.

use super::lines::{Props, is_web_url};
use crate::calls;
use crate::model::Conference;

const MAX_URL_BYTES: usize = 4 * 1024;

pub(super) fn from_properties(props: &Props) -> Option<Conference> {
    [
        "X-GOOGLE-CONFERENCE",
        "X-MICROSOFT-SKYPETEAMSMEETINGURL",
        "CONFERENCE",
    ]
    .iter()
    .flat_map(|name| props.all(name))
    .find_map(|prop| {
        let url = prop.value.trim();
        // CONFERENCE can also hold a phone number or a chat address.
        if !is_web_url(url) || url.len() > MAX_URL_BYTES {
            return None;
        }
        Some(Conference {
            url: url.to_string(),
            label: calls::service_of(url).map(|service| service.name.to_string()),
        })
    })
}
