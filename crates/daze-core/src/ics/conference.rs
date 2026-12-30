//! Finding the link that joins an event's video meeting.

use reqwest::Url;

use super::lines::{Props, is_web_url, truncate};
use crate::model::Conference;

const MAX_SCANNED_BYTES: usize = 64 * 1024;
const MAX_URL_BYTES: usize = 4 * 1024;

/// Finds a video-meeting link (Meet, Zoom, Teams, Webex, FaceTime, ...) in an event's
/// fields.
///
/// The location is searched first, then the URL, then the notes, since notes may mention
/// other meetings. Links a mail gateway has wrapped are unwrapped, and help, dial-in and
/// settings pages on a meeting service's site don't count. The link is always `https`.
pub fn detect_conference(
    location: Option<&str>,
    notes: Option<&str>,
    url: Option<&str>,
) -> Option<Conference> {
    [location, url, notes]
        .into_iter()
        .flatten()
        .find_map(find_in_text)
}

/// The meeting link a feed gives in a property of its own, which needs no guessing.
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
        let service = Url::parse(url).ok().and_then(|url| service_name(&url));
        Some(Conference {
            url: url.to_string(),
            label: service.map(str::to_string),
        })
    })
}

fn find_in_text(text: &str) -> Option<Conference> {
    truncate(text, MAX_SCANNED_BYTES)
        .split(|c: char| c.is_whitespace() || c.is_control() || "<>\"'()[]{}|\\".contains(c))
        .filter(|word| word.len() <= MAX_URL_BYTES && word.contains('.') && word.contains('/'))
        .find_map(meeting_in_word)
}

fn meeting_in_word(word: &str) -> Option<Conference> {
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
    let mut url = unwrap(Url::parse(&address).ok()?);
    let service = service_name(&url)?;
    // Every service listed serves HTTPS, and some old invitations say http.
    let _ = url.set_scheme("https");
    Some(Conference {
        url: url.to_string(),
        label: Some(service.to_string()),
    })
}

/// Outlook's Safe Links and Google's redirector hide the real address in a parameter.
fn unwrap(url: Url) -> Url {
    let host = url.host_str().unwrap_or_default();
    let parameter = if is_host(host, "safelinks.protection.outlook.com") {
        "url"
    } else if host == "www.google.com" && url.path() == "/url" {
        "q"
    } else {
        return url;
    };
    url.query_pairs()
        .find(|(name, _)| name == parameter)
        .and_then(|(_, target)| Url::parse(&target).ok())
        .filter(|target| matches!(target.scheme(), "http" | "https"))
        .unwrap_or(url)
}

fn is_host(host: &str, domain: &str) -> bool {
    host.strip_suffix(domain)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

/// The meeting service a URL joins, or `None` if it isn't a link that joins a meeting.
fn service_name(url: &Url) -> Option<&'static str> {
    let host = url.host_str()?;
    let path = url.path();
    let on = |domain| is_host(host, domain);
    let under = |prefixes: &[&str]| {
        prefixes
            .iter()
            .any(|prefix| path.len() > prefix.len() && path.starts_with(prefix))
    };
    let has_path = path.len() > 1;

    if host == "meet.google.com" && has_path {
        return Some("Google Meet");
    }
    if (on("zoom.us") || on("zoom.com") || on("zoomgov.com"))
        && under(&["/j/", "/my/", "/w/", "/s/", "/wc/"])
    {
        return Some("Zoom");
    }
    if (on("teams.microsoft.com") || on("teams.live.com") || on("teams.microsoft.us"))
        && under(&["/l/meetup-join/", "/meet/"])
    {
        return Some("Microsoft Teams");
    }
    if on("webex.com")
        && (under(&["/meet/", "/join/"])
            || ["/j.php", "/wbxmjs/", "/webappng/sites/"]
                .iter()
                .any(|part| path.contains(part)))
    {
        return Some("Webex");
    }
    if host == "facetime.apple.com" && path.starts_with("/join") {
        return Some("FaceTime");
    }
    if host == "meet.goto.com" && has_path || on("gotomeeting.com") && under(&["/join/"]) {
        return Some("GoTo Meeting");
    }
    if (host == "join.skype.com" || host == "meet.lync.com") && has_path {
        return Some("Skype");
    }
    if on("ringcentral.com") && under(&["/join/", "/j/"]) {
        return Some("RingCentral");
    }
    if host == "app.slack.com" && under(&["/huddle/"]) {
        return Some("Slack");
    }
    if host == "chime.aws" && has_path {
        return Some("Amazon Chime");
    }
    if host == "whereby.com" && has_path && !under(&["/information", "/blog"]) {
        return Some("Whereby");
    }
    if host == "meet.jit.si" && has_path {
        return Some("Jitsi Meet");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Option<(String, String)> {
        detect_conference(None, Some(text), None)
            .map(|conference| (conference.label.unwrap(), conference.url))
    }

    #[test]
    fn meeting_links_are_found_and_named() {
        for (text, label, url) in [
            (
                "Join: https://meet.google.com/abc-defg-hij.",
                "Google Meet",
                "https://meet.google.com/abc-defg-hij",
            ),
            (
                "<a href=\"https://us02web.zoom.us/j/123?pwd=x&amp;from=y\">Join</a>",
                "Zoom",
                "https://us02web.zoom.us/j/123?pwd=x&from=y",
            ),
            ("zoom.us/j/555", "Zoom", "https://zoom.us/j/555"),
            (
                "Join<https://teams.microsoft.com/l/meetup-join/19%3ameeting_x/0?context=y>",
                "Microsoft Teams",
                "https://teams.microsoft.com/l/meetup-join/19%3ameeting_x/0?context=y",
            ),
            (
                "https://nam12.safelinks.protection.outlook.com/?url=https%3A%2F%2Fteams.live.com%2Fmeet%2F42&data=z",
                "Microsoft Teams",
                "https://teams.live.com/meet/42",
            ),
            (
                "https://example.webex.com/example/j.php?MTID=m1",
                "Webex",
                "https://example.webex.com/example/j.php?MTID=m1",
            ),
            (
                "https://facetime.apple.com/join#v=1&p=abc",
                "FaceTime",
                "https://facetime.apple.com/join#v=1&p=abc",
            ),
        ] {
            assert_eq!(found(text), Some((label.into(), url.into())), "{text}");
        }
    }

    #[test]
    fn pages_that_do_not_join_a_meeting_are_ignored() {
        for text in [
            "https://support.zoom.us/hc/en-us",
            "Find your local number: https://us02web.zoom.us/u/abc",
            "https://notzoom.us/j/1",
            "https://zoom.us.example.com/j/1",
            "https://meet.google.com/",
            "https://teams.microsoft.com/meetingOptions/?organizerId=1",
            "Room 4/5. Bring lunch",
            "",
        ] {
            assert_eq!(found(text), None, "{text}");
        }
    }

    #[test]
    fn only_web_links_are_returned() {
        for text in [
            "javascript://zoom.us/j/1",
            "file:///zoom.us/j/1",
            "zoommtg://zoom.us/join?confno=1",
            "msteams://teams.microsoft.com/l/meetup-join/1",
            "https://www.google.com/url?q=javascript://zoom.us/j/1",
        ] {
            let conference = detect_conference(Some(text), Some(text), Some(text));
            assert_eq!(conference, None, "{text}");
        }
        // A meeting address inside or beside something else comes out as a plain web link.
        for text in ["http://zoom.us/j/1", "javascript:alert(1)//zoom.us/j/1"] {
            assert_eq!(found(text).unwrap().1, "https://zoom.us/j/1", "{text}");
        }
    }

    #[test]
    fn the_location_wins_over_the_notes() {
        let conference = detect_conference(
            Some("https://zoom.us/j/1"),
            Some("https://meet.google.com/abc-defg-hij"),
            None,
        );
        assert_eq!(conference.unwrap().url, "https://zoom.us/j/1");
    }
}
