use std::collections::BTreeSet;

use super::*;

fn found(text: &str) -> Option<(String, String)> {
    detect_conference(None, Some(text), None)
        .map(|conference| (conference.label.unwrap(), conference.url))
}

/// Returns the recognized service IDs from notes and from location.
fn services_in(text: &str) -> [Option<&'static str>; 2] {
    [
        detect_conference(None, Some(text), None),
        detect_conference(Some(text), None, None),
    ]
    .map(|found| found.map(|conference| service_of(&conference.url).unwrap().id))
}

const JOIN_LINKS: &[(&str, &str)] = &[
    (
        "facetime",
        "https://facetime.apple.com/join#v=1&p=abc&k=def",
    ),
    ("google-meet", "https://meet.google.com/abc-defg-hij"),
    ("google-meet", "https://meet.google.com/lookup/studio-sync"),
    ("zoom", "https://zoom.us/j/93123456789?pwd=aB3.1"),
    ("zoom", "https://us02web.zoom.us/w/93123456789?tk=x"),
    ("zoom", "https://pottery.zoom.us/my/mara.quill"),
    ("zoom", "https://agency.zoomgov.com/j/1601234567"),
    ("zoom", "https://events.zoom.us/ejl/AbC123"),
    (
        "teams",
        "https://teams.microsoft.com/l/meetup-join/19%3ameeting_x%40thread.v2/0?context=y",
    ),
    ("teams", "https://teams.live.com/meet/9312345678901?p=Ab1"),
    (
        "teams",
        "https://gov.teams.microsoft.us/l/meetup-join/19%3ax/0",
    ),
    ("teams", "https://teams.cloud.microsoft/meet/2312345?p=x"),
    ("webex", "https://example.webex.com/meet/mara.quill"),
    ("webex", "https://example.webex.com/example/j.php?MTID=m1"),
    (
        "webex",
        "https://example.webex.com/webappng/sites/example/meeting/download/0a1b",
    ),
    ("whatsapp", "https://call.whatsapp.com/video/AbCdEf123"),
    ("signal", "https://signal.link/call/#key=bcdf-ghkm-npqr"),
    ("slack", "https://app.slack.com/huddle/T0123ABCD/C0123ABCD"),
    ("goto", "https://meet.goto.com/123456789"),
    ("goto", "https://gotomeet.me/maraquill"),
    ("goto", "https://global.gotomeeting.com/join/123456789"),
    ("goto", "https://app.goto.com/meeting/123456789"),
    ("ringcentral", "https://v.ringcentral.com/join/123456789"),
    (
        "ringcentral",
        "https://meetings.ringcentral.com/j/1491234567",
    ),
    ("chime", "https://chime.aws/1234567890"),
    ("chime", "https://app.chime.aws/meetings/1234567890"),
    ("whereby", "https://whereby.com/mara-quill"),
    ("whereby", "https://pottery.whereby.com/kiln"),
    ("jitsi", "https://meet.jit.si/KilnTalk"),
    ("8x8", "https://8x8.vc/pottery/kiln-talk"),
    ("bigbluebutton", "https://bbb.example.edu/b/mar-wew-ke6"),
    (
        "bigbluebutton",
        "https://bbb.example.edu/rooms/mar-wew-ke6-x2c/join",
    ),
    ("voov", "https://voovmeeting.com/dm/AbC123"),
    ("voov", "https://meeting.tencent.com/dm/AbC123"),
    ("lifesize", "https://call.lifesizecloud.com/1234567"),
    ("dialpad", "https://meetings.dialpad.com/room/maraquill"),
    ("dialpad", "https://www.uberconference.com/room/maraquill"),
    ("vonage", "https://meetings.vonage.com/123456789"),
    (
        "vonage",
        "https://meetings.vonage.com/?room_token=1a&participant_token=2b",
    ),
    ("vidyo", "https://pottery.platform.vidyo.io/join/AbC123"),
    ("3cx", "https://pottery.3cx.net/join/PNVkf2dCVT"),
    ("mitel", "https://meet.mitel.io/123-456-789"),
    ("telemost", "https://telemost.yandex.ru/j/12345678901234"),
    ("telemost", "https://telemost.360.yandex.ru/j/1234567890"),
    (
        "net2phone",
        "https://huddle.net2phone.com/ede-6a6-lna?guestPassword=x",
    ),
    (
        "gather",
        "https://app.v2.gather.town/app/kiln-1a2b/meeting/3c4d",
    ),
    (
        "gather",
        "https://app.gather.town/app/1a2b/kiln?spawnToken=3c4d",
    ),
    ("roam", "https://ro.am/join/abc123"),
    ("roam", "https://ro.am/r/#/d/abc123"),
    ("riverside", "https://riverside.fm/studio/kiln-talk?t=1a2b"),
    ("tuple", "https://tuple.app/c/V1StGXR8"),
    ("coscreen", "https://join.coscreen.co/kiln/1a2b"),
    ("focusmate", "https://www.focusmate.com/session/1a2b3c"),
    ("doxy", "https://doxy.me/drquill"),
    (
        "simplepractice",
        "https://video.simplepractice.com/appt-1a2b3c",
    ),
    ("theranest", "https://meet.thera-link.com/session/1a2b"),
    (
        "securevideo",
        "https://hub.securevideo.com/Pass/Join/123456",
    ),
    (
        "practice-better",
        "https://my.practicebetter.io/sessions/video/1a2b",
    ),
    (
        "psychology-today",
        "https://sessions.psychologytoday.com/mara-quill",
    ),
    ("beacon", "https://beaconx.com/room/1a2b"),
    ("skype", "https://join.skype.com/AbC123"),
    ("proton", "https://meet.proton.me/join/id-ABC123#pwd-xyz"),
    ("zoho", "https://meeting.zoho.eu/meeting/join/1234567890"),
    ("zoho", "https://meet.zoho.com/abc-defg-hij"),
    ("lark", "https://vc.larksuite.com/j/123456789"),
    ("cal-video", "https://app.cal.com/video/1a2b3c"),
    ("pop", "https://pop.com/j/123-456"),
];

/// Collaboration links recognized only in an event's location or URL.
const PLACE_LINKS: &[(&str, &str)] = &[
    ("miro", "https://miro.com/app/board/uXjV123=/"),
    ("granola", "https://notes.granola.ai/d/1a2b3c"),
    ("discord", "https://discord.com/channels/123/456"),
    ("discord", "https://discord.gg/kiln"),
    ("gather", "https://app.gather.town/app/1a2b/kiln"),
];

#[test]
fn every_service_is_recognized_by_its_links() {
    for (id, link) in JOIN_LINKS {
        assert_eq!(services_in(link), [Some(*id), Some(*id)], "{link}");
    }
    for (id, link) in PLACE_LINKS {
        assert_eq!(services_in(link), [None, Some(*id)], "{link}");
    }
    let covered: BTreeSet<&str> = JOIN_LINKS
        .iter()
        .chain(PLACE_LINKS)
        .map(|(id, _)| *id)
        .collect();
    let known: BTreeSet<&str> = all_services().iter().map(|service| service.id).collect();
    assert_eq!(covered, known, "missing test example for service");
    assert_eq!(known.len(), all_services().len(), "duplicate service ID");
}

#[test]
fn pages_that_do_not_join_a_call_are_ignored() {
    for text in [
        "https://support.zoom.us/hc/en-us",
        "Find your local number: https://us02web.zoom.us/u/abc",
        "https://zoom.us/meeting/register/tJ0",
        "https://zoom.us/rec/share/abc",
        "https://notzoom.us/j/1",
        "https://zoom.us.example.com/j/1",
        "https://zoom.us@example.com/j/1",
        "https://meet.google.com/",
        "https://meet.google.com/about",
        "https://meet.google.com/tel/abc",
        "https://tel.meet/abc-defg-hij?pin=1",
        "https://teams.microsoft.com/meetingOptions/?organizerId=1",
        "https://teams.microsoft.com/l/channel/19%3ax/General",
        "https://dialin.teams.microsoft.com/1a2b?id=1",
        "https://example.webex.com/example/globalcallin.php?MTID=m1",
        "https://example.webex.com/webappng/sites/example/recording/play/1a",
        "https://help.webex.com/meet",
        "https://wa.me/15555550100",
        "https://chat.whatsapp.com/AbC",
        "https://signal.group/#CjQKIA",
        "https://signal.link/call/",
        "https://app.slack.com/client/T0123ABCD/C0123ABCD",
        "https://support.goto.com/meeting",
        "https://v.ringcentral.com/recordings/1a",
        "Dial-in numbers: https://chime.aws/dialinnumbers/",
        "https://whereby.com/information/tos",
        "https://help.whereby.com/article",
        "https://www.whereby.com/pricing",
        "https://meet.jit.si/static/dialInInfo.html?room=x",
        "https://8x8.vc/static/dialin.html",
        "https://bbb.example.edu/b/",
        "https://example.com/b/how-to-do",
        "https://example.com/b/the-big-kiln-sale",
        "https://example.com/rooms/a-b-c/join",
        "https://call.lifesizecloud.com/numbers",
        "https://call.lifesizecloud.com/otherways/123",
        "https://meetings.dialpad.com/login",
        "https://meetings.vonage.com/",
        "https://developer.vidyo.io/join/x",
        "https://www.3cx.com/blog/join/",
        "https://telemost.yandex.ru/",
        "https://ro.am/maraquill",
        "https://ro.am/r/#/login",
        "https://riverside.fm/blog/studio",
        "https://tuple.app/pricing",
        "https://www.focusmate.com/dashboard",
        "https://doxy.me/pricing",
        "https://doxy.me/about/careers",
        "https://help.doxy.me/room",
        "https://www.simplepractice.com/appt-x",
        "https://pottery.theranest.com/home",
        "https://hub.securevideo.com/Account/Login",
        "https://my.practicebetter.io/clients",
        "https://sessions.psychologytoday.com/dashboard",
        "https://miro.com/pricing",
        "https://www.granola.ai/blog",
        "https://discord.com/developers",
        "https://meet.proton.me/dashboard",
        "https://meeting.zoho.com/meeting/register?sessionId=1",
        "https://www.larksuite.com/en_us/j",
        "https://app.cal.com/event-types",
        "Room 4/5. Bring lunch",
        "",
    ] {
        assert_eq!(services_in(text), [None, None], "{text}");
    }
}

#[test]
fn links_are_found_in_text_and_named() {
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
            "https://facetime.apple.com/join#v=1&p=abc",
            "FaceTime",
            "https://facetime.apple.com/join#v=1&p=abc",
        ),
    ] {
        assert_eq!(found(text), Some((label.into(), url.into())), "{text}");
    }
}

#[test]
fn addresses_wrapped_by_mail_gateways_are_unwrapped() {
    let zoom = "https://us02web.zoom.us/j/93123456789?pwd=a-b_c";
    for text in [
        "https://nam12.safelinks.protection.outlook.com/?url=https%3A%2F%2Fus02web.zoom.us%2Fj%2F93123456789%3Fpwd%3Da-b_c&data=z",
        "https://www.google.com/url?q=https://us02web.zoom.us/j/93123456789?pwd%3Da-b_c&sa=D",
        "https://urldefense.proofpoint.com/v2/url?u=https-3A__us02web.zoom.us_j_93123456789-3Fpwd-3Da-2Db-5Fc&d=DwMFaQ&c=x",
        "https://urldefense.com/v3/__https://us02web.zoom.us/j/93123456789?pwd=a-b_c__;!!OToaGQ!abc_$",
        // `?` and the run `a-b` are encoded in the replacement table.
        "https://urldefense.com/v3/__https://us02web.zoom.us/j/93123456789*pwd=**B_c__;P2EtYg!!OToaGQ!abc$",
        "https://linkprotect.cudasvc.com/url?a=https%3a%2f%2fus02web.zoom.us%2fj%2f93123456789%3fpwd%3da-b_c&c=E,1,x",
        "https://secure-web.cisco.com/1abc/https%3A%2F%2Fus02web.zoom.us%2Fj%2F93123456789%3Fpwd%3Da-b_c",
        // Nested mail gateways.
        "https://eur01.safelinks.protection.outlook.com/?url=https%3A%2F%2Furldefense.com%2Fv3%2F__https%3A%2F%2Fus02web.zoom.us%2Fj%2F93123456789%3Fpwd%3Da-b_c__%3B!!x!y%24",
    ] {
        assert_eq!(found(text), Some(("Zoom".into(), zoom.into())), "{text}");
    }
    for text in [
        "https://urldefense.com/v3/__https://us02web.zoom.us/j/1*__;!!x$",
        "https://urldefense.com/v3/__https://us02web.zoom.us/j/1**__;Pz1!!x$",
        "https://urldefense.com/v3/__https://us02web.zoom.us/j/1",
        "https://urldefense.com/v3/__javascript://zoom.us/j/1__;!!x$",
        "https://urldefense.proofpoint.com/v2/url?u=https-ZZ&d=x",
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
    // Meeting URLs with http or junk prefixes are normalized to plain https links.
    for text in ["http://zoom.us/j/1", "javascript:alert(1)//zoom.us/j/1"] {
        assert_eq!(found(text).unwrap().1, "https://zoom.us/j/1", "{text}");
    }
}

#[test]
fn the_surest_link_wins_and_then_the_location() {
    let zoom = "https://zoom.us/j/1";
    let meet = "https://meet.google.com/abc-defg-hij";
    let room = "https://bbb.example.edu/b/mar-wew-ke6";
    let board = "https://miro.com/app/board/uXjV123=/";
    let both = format!("Slides {room} then {meet}");
    for (location, notes, url, expected) in [
        (Some(zoom), Some(meet), None, zoom),
        (None, Some(meet), Some(zoom), zoom),
        (Some(board), Some(meet), None, meet),
        (Some(board), Some(room), None, room),
        (Some(room), Some(meet), None, meet),
        (None, Some(both.as_str()), None, meet),
        (Some(board), None, None, board),
    ] {
        let conference = detect_conference(location, notes, url).unwrap();
        assert_eq!(conference.url, expected, "{location:?} {notes:?} {url:?}");
    }
}

#[test]
fn app_links_are_built_for_the_services_that_need_one() {
    use AppPlatform::{Mac, Phone};
    for (link, mac, phone) in [
        (
            "https://us02web.zoom.us/j/93123456789?pwd=aB3.1&from=addon",
            Some("zoommtg://zoom.us/join?action=join&confno=93123456789&pwd=aB3.1"),
            Some("zoomus://zoom.us/join?action=join&confno=93123456789&pwd=aB3.1"),
        ),
        (
            "https://agency.zoomgov.com/j/1601234567",
            Some("zoommtg://zoomgov.com/join?action=join&confno=1601234567"),
            Some("zoomus://zoomgov.com/join?action=join&confno=1601234567"),
        ),
        // Zoom's custom scheme does not support personal rooms or tokenized links.
        ("https://zoom.us/my/mara.quill", None, None),
        ("https://zoom.us/w/93123456789?tk=x", None, None),
        ("https://zoom.us/j/93123456789?tk=x", None, None),
        (
            "https://teams.microsoft.com/l/meetup-join/19%3ameeting_x%40thread.v2/0?context=%7b%22Tid%22%3a%221%22%7d",
            Some(
                "msteams://teams.microsoft.com/l/meetup-join/19%3Ameeting_x%40thread.v2/0?context=%7B%22Tid%22%3A%221%22%7D",
            ),
            Some(
                "msteams://teams.microsoft.com/l/meetup-join/19%3Ameeting_x%40thread.v2/0?context=%7B%22Tid%22%3A%221%22%7D",
            ),
        ),
        (
            "https://gov.teams.microsoft.us/l/meetup-join/19%3ax/0",
            None,
            None,
        ),
        (
            "https://app.slack.com/huddle/T0123ABCD/C0123ABCD",
            Some("slack://join-huddle?team=T0123ABCD&id=C0123ABCD"),
            Some("slack://join-huddle?team=T0123ABCD&id=C0123ABCD"),
        ),
        (
            "https://signal.link/call/#key=bcdf-ghkm",
            Some("sgnl://signal.link/call/#key=bcdf-ghkm"),
            None,
        ),
        (
            "https://meet.jit.si/Kiln%20Talk",
            Some("jitsi-meet://meet.jit.si/Kiln%20Talk"),
            None,
        ),
        (
            "https://tuple.app/c/V1StGXR8",
            Some("tuple://c/V1StGXR8"),
            None,
        ),
        // Services whose apps handle universal web links directly (or unrecognized hosts).
        ("https://facetime.apple.com/join#v=1&p=abc", None, None),
        ("https://meet.google.com/abc-defg-hij", None, None),
        ("https://example.com/j/93123456789", None, None),
    ] {
        assert_eq!(app_link(link, Mac).as_deref(), mac, "{link}");
        assert_eq!(app_link(link, Phone).as_deref(), phone, "{link}");
    }
}

#[test]
fn hostile_links_cannot_add_anything_to_an_app_link() {
    for (link, expected) in [
        // Extra parameters injected into the password remain percent-encoded inside `pwd`.
        (
            "https://zoom.us/j/93123456789?pwd=x%26action%3Dstart%26confno%3D1%23%0A",
            Some(
                "zoommtg://zoom.us/join?action=join&confno=93123456789&pwd=x%26action%3Dstart%26confno%3D1%23%0A",
            ),
        ),
        ("https://zoom.us/j/93123456789&action=start", None),
        ("https://zoom.us/j/931234567890123456789", None),
        ("https://zoom.us/j/9312345678%39", None),
        ("https://zoom.us/j/93123456789/../../start", None),
        ("zoommtg://zoom.us/j/93123456789", None),
        ("javascript://zoom.us/j/93123456789", None),
        (
            "https://teams.microsoft.com/l/meetup-join/19%3Ax%2F..%2F..%2Fstart/0?context=a%26b%3Dc&deeplink=calc%3A",
            Some(
                "msteams://teams.microsoft.com/l/meetup-join/19%3Ax%2F..%2F..%2Fstart/0?context=a%26b%3Dc",
            ),
        ),
        ("https://app.slack.com/huddle/T1/C1%26x=1", None),
        ("https://app.slack.com/huddle/T1", None),
        ("https://signal.link/call/#key=ab&x=%0a", None),
        // Strip fragment so Jitsi cannot apply untrusted config overrides.
        (
            "https://meet.jit.si/Kiln#config.startWithAudioMuted=false",
            Some("jitsi-meet://meet.jit.si/Kiln"),
        ),
        ("https://meet.jit.si/Kiln?jwt=abc", None),
        ("https://tuple.app/c/a%3Fb%23c", Some("tuple://c/a%3Fb%23c")),
    ] {
        assert_eq!(
            app_link(link, AppPlatform::Mac).as_deref(),
            expected,
            "{link}"
        );
    }
}
