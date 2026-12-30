//! Video calls: what the app needs to open one in the service's own app.

use daze_core::calls::{self, AppPlatform};
use daze_core::model as m;

use crate::types::ConferenceView;

/// A calling service Daze recognizes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CallServiceView {
    /// The value of [`ConferenceView::service`]. Never changes, so settings can hold it.
    pub id: String,
    pub name: String,
    /// The URL scheme of the service's Mac app, if Daze builds links for it.
    pub mac_scheme: Option<String>,
    /// Bundle IDs of Mac apps that open the service's web links themselves.
    pub mac_apps: Vec<String>,
}

/// Every service Daze recognizes, the most common first.
#[uniffi::export]
pub fn call_services() -> Vec<CallServiceView> {
    calls::all_services()
        .iter()
        .map(|service| CallServiceView {
            id: service.id.to_string(),
            name: service.name.to_string(),
            mac_scheme: service.mac_scheme().map(str::to_string),
            mac_apps: service.mac_apps.iter().map(|id| id.to_string()).collect(),
        })
        .collect()
}

/// The service and app link are worked out here rather than stored, so events saved before
/// Daze knew a service gain them too.
impl From<m::Conference> for ConferenceView {
    fn from(conference: m::Conference) -> Self {
        let service = calls::service_of(&conference.url);
        Self {
            label: conference
                .label
                .or_else(|| service.map(|service| service.name.to_string())),
            service: service.map(|service| service.id.to_string()),
            app_url: calls::app_link(&conference.url, AppPlatform::CURRENT),
            url: conference.url,
        }
    }
}

/// The call of a pushed alert: the link it carries, or else one in its location, for an alert
/// that had no room for the link or came from an older version. A location cut to fit the
/// alert ends in an ellipsis, and a link cut with it would lead nowhere.
pub(crate) fn call_in_alert(call: Option<&str>, location: Option<&str>) -> Option<ConferenceView> {
    let location = location.filter(|location| !location.ends_with('…'));
    call.and_then(calls::conference_at)
        .or_else(|| calls::detect_conference(location, None, None))
        .map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_link_gains_its_service_and_app_link() {
        let view = ConferenceView::from(m::Conference {
            url: "https://us02web.zoom.us/j/93123456789?pwd=x".into(),
            label: None,
        });
        assert_eq!(view.label.as_deref(), Some("Zoom"));
        assert_eq!(view.service.as_deref(), Some("zoom"));
        assert!(view.app_url.unwrap().ends_with("&confno=93123456789&pwd=x"));

        let unknown = ConferenceView::from(m::Conference {
            url: "https://calls.example.com/1".into(),
            label: Some("Example".into()),
        });
        assert_eq!(unknown.label.as_deref(), Some("Example"));
        assert_eq!((unknown.service, unknown.app_url), (None, None));
    }

    #[test]
    fn a_link_cut_short_with_its_location_is_not_offered() {
        let link = "https://whereby.com/mara-quill";
        assert_eq!(call_in_alert(None, Some(link)).unwrap().url, link);
        assert_eq!(
            call_in_alert(None, Some("https://whereby.com/mara-q…")),
            None
        );
        assert_eq!(call_in_alert(None, None), None);
    }

    #[test]
    fn the_link_an_alert_carries_is_checked_like_any_other() {
        let place = Some("https://whereby.com/mara-quill");
        let zoom = call_in_alert(Some("https://us02web.zoom.us/j/93123456789"), place).unwrap();
        assert_eq!(zoom.service.as_deref(), Some("zoom"));
        assert!(zoom.app_url.is_some());
        // An event can have a call Daze doesn't know the service of.
        let other = call_in_alert(Some("https://calls.example.com/1"), place).unwrap();
        assert_eq!(other.url, "https://calls.example.com/1");
        assert_eq!((other.service, other.app_url), (None, None));
        for bad in [
            "zoomus://zoom.us/join?confno=1",
            "javascript:alert(1)",
            "file:///etc",
            "",
        ] {
            assert_eq!(call_in_alert(Some(bad), None), None, "{bad}");
        }
    }
}
