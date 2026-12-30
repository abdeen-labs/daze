//! What the join links of each calling service look like.
//!
//! The shapes come from the services' own documentation, the paths their apps claim in the
//! `apple-app-site-association` file on their site, and their sites' live behavior. An entry
//! marked "Unverified" had no such source for its path, so it relies on a host used only for
//! calls, or on the most specific path known.

use url::Url;

use super::app_link::AppLink;

/// How sure it is that a link joins a call. The surest comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Confidence {
    /// The link does nothing but join a call.
    Call,
    /// The path has the distinctive shape of a self-hosted service, on a host nobody can list.
    Lookalike,
    /// A place where a call can happen, but that people link to for other reasons too.
    Place,
}

#[derive(Debug)]
pub struct Service {
    /// Stays the same across versions: settings refer to it.
    pub id: &'static str,
    pub name: &'static str,
    shapes: &'static [Shape],
    pub(super) app_link: Option<AppLink>,
    /// Bundle IDs of Mac apps that open the service's web links themselves.
    pub mac_apps: &'static [&'static str],
}

impl Service {
    /// The URL scheme of the service's app on the Mac, if Daze can build links for it.
    pub fn mac_scheme(&self) -> Option<&'static str> {
        self.app_link.map(AppLink::mac_scheme)
    }
}

#[derive(Debug, Clone, Copy)]
enum Host {
    Is(&'static str),
    /// The domain itself or anything under it.
    Within(&'static str),
    /// Only something under the domain.
    Below(&'static str),
    Any,
}

/// One kind of link. See [`fits`] for what a path pattern can hold.
#[derive(Debug, Clone, Copy)]
struct Shape {
    hosts: &'static [Host],
    paths: &'static [&'static str],
    /// First path segments, or subdomains, that are pages of the service and not calls.
    except: &'static [&'static str],
    /// The query must hold at least one of these, if any are listed.
    query: &'static [&'static str],
    /// The fragment must start with this.
    fragment: &'static str,
    confidence: Confidence,
}

const fn shape(hosts: &'static [Host], paths: &'static [&'static str]) -> Shape {
    Shape {
        hosts,
        paths,
        except: &[],
        query: &[],
        fragment: "",
        confidence: Confidence::Call,
    }
}

impl Shape {
    const fn except(mut self, pages: &'static [&'static str]) -> Self {
        self.except = pages;
        self
    }

    const fn query(mut self, names: &'static [&'static str]) -> Self {
        self.query = names;
        self
    }

    const fn fragment(mut self, start: &'static str) -> Self {
        self.fragment = start;
        self
    }

    const fn confidence(mut self, confidence: Confidence) -> Self {
        self.confidence = confidence;
        self
    }
}

const fn service(id: &'static str, name: &'static str, shapes: &'static [Shape]) -> Service {
    Service {
        id,
        name,
        shapes,
        app_link: None,
        mac_apps: &[],
    }
}

impl Service {
    const fn app_link(mut self, app_link: AppLink) -> Self {
        self.app_link = Some(app_link);
        self
    }

    const fn mac_apps(mut self, bundle_ids: &'static [&'static str]) -> Self {
        self.mac_apps = bundle_ids;
        self
    }
}

use Confidence::{Lookalike, Place};
use Host::{Any, Below, Is, Within};

pub(super) static SERVICES: &[Service] = &[
    service(
        "facetime",
        "FaceTime",
        &[shape(&[Is("facetime.apple.com")], &["/join/**"])],
    )
    .mac_apps(&["com.apple.FaceTime"]),
    service(
        "google-meet",
        "Google Meet",
        // Besides codes such as abc-defg-hij, a Workspace meeting can have any nickname.
        &[
            shape(&[Is("meet.google.com")], &["/*"]).except(&[
                "_auth",
                "_embed-consent",
                "_meet",
                "_reload-embedded-meet",
                "about",
                "accounts",
                "landing",
                "livestream",
                "lookup",
                "new",
                "rates",
                "stream",
                "tel",
            ]),
            shape(&[Is("meet.google.com")], &["/lookup/*", "/stream/*"]),
        ],
    ),
    service(
        "zoom",
        "Zoom",
        &[
            shape(
                &[
                    Within("zoom.us"),
                    Within("zoom.com"),
                    Within("zoomgov.com"),
                    Within("zoom-x.de"),
                ],
                &["/j/*/**", "/my/*/**", "/w/*/**", "/s/*/**", "/wc/*/**"],
            ),
            shape(&[Is("events.zoom.us")], &["/ejl/*"]),
        ],
    )
    .app_link(AppLink::Zoom),
    service(
        "teams",
        "Microsoft Teams",
        &[shape(
            &[
                Within("teams.microsoft.com"),
                Within("teams.live.com"),
                Within("teams.microsoft.us"),
                Is("teams.cloud.microsoft"),
            ],
            &["/l/meetup-join/*/**", "/meet/*/**"],
        )],
    )
    .app_link(AppLink::Teams),
    service(
        "webex",
        "Webex",
        &[
            shape(
                &[Within("webex.com")],
                &[
                    "/meet/*/**",
                    "/join/*/**",
                    "/m/*",
                    "/j.php",
                    "/*/j.php",
                    "/wbxmjs/*/**",
                    "/webappng/sites/*/meeting/*/*/**",
                ],
            ),
            shape(&[Within("webex.com")], &["/*/e.php"]).query(&["MTID"]),
        ],
    )
    .mac_apps(&["Cisco-Systems.Spark"]),
    service(
        "whatsapp",
        "WhatsApp",
        // Unverified path, on a host used only for calls. The Mac app doesn't open these links
        // itself, though the iPhone app does.
        &[shape(&[Is("call.whatsapp.com")], &["/*/**"])],
    ),
    service(
        "signal",
        "Signal",
        // A signal.group link is an invitation to a chat.
        &[shape(&[Is("signal.link")], &["/call"]).fragment("key=")],
    )
    .app_link(AppLink::Signal),
    service(
        "slack",
        "Slack",
        &[shape(&[Is("app.slack.com")], &["/huddle/*/**"])],
    )
    .app_link(AppLink::Slack),
    service(
        "goto",
        "GoTo Meeting",
        &[
            shape(&[Is("meet.goto.com")], &["/*/**"]),
            shape(&[Is("gotomeet.me"), Is("www.gotomeet.me")], &["/*"]),
            shape(&[Within("gotomeeting.com")], &["/join/*/**"]),
            shape(
                &[Is("app.goto.com")],
                &["/meet/*", "/meeting/*", "/meetings/meeting/*"],
            ),
        ],
    ),
    service(
        "ringcentral",
        "RingCentral",
        &[shape(
            &[Within("ringcentral.com")],
            &[
                "/j/*/**",
                "/join/*/**",
                "/welcome/join/*/**",
                "/w/join/*/**",
                "/w/a/join/*/**",
                "/conf/on/*/**",
            ],
        )],
    ),
    service(
        "chime",
        "Amazon Chime",
        &[
            shape(&[Is("chime.aws")], &["/*"]).except(&["dialinnumbers", "download"]),
            shape(&[Is("app.chime.aws")], &["/meetings/*"]),
        ],
    ),
    service(
        "whereby",
        "Whereby",
        &[shape(&[Within("whereby.com")], &["/*"]).except(&[
            "api",
            "blog",
            "docs",
            "help",
            "information",
            "org",
            "static",
            "unsubscribe",
            "user",
            "www",
        ])],
    ),
    service(
        "jitsi",
        "Jitsi Meet",
        // On other hosts a room is just a word after the slash, like any other page.
        &[shape(&[Is("meet.jit.si")], &["/*/**"]).except(&["static"])],
    )
    .app_link(AppLink::Jitsi),
    service(
        "8x8",
        "8x8",
        &[shape(&[Is("8x8.vc")], &["/*/*/**"]).except(&["static"])],
    ),
    service(
        "bigbluebutton",
        "BigBlueButton",
        // Self-hosted. These are the room links of its usual front end, Greenlight 2 and 3.
        &[shape(&[Any], &["/b/{room}", "/rooms/{room}/join"]).confidence(Lookalike)],
    ),
    service(
        "voov",
        "VooV Meeting",
        &[shape(
            &[
                Is("voovmeeting.com"),
                Is("www.voovmeeting.com"),
                Is("meeting.tencent.com"),
            ],
            &["/dm/*", "/p/*", "/s/*"],
        )],
    ),
    service(
        "lifesize",
        "Lifesize",
        &[shape(
            &[Is("call.lifesizecloud.com"), Is("call.lifesize.com")],
            &["/*"],
        )
        .except(&["downloads", "numbers", "otherways", "pstn"])],
    ),
    service(
        "dialpad",
        "Dialpad Meetings",
        &[shape(
            &[
                Is("meetings.dialpad.com"),
                Is("uberconference.com"),
                Is("www.uberconference.com"),
            ],
            &["/room/*", "/m/*"],
        )],
    ),
    service(
        "vonage",
        "Vonage Meetings",
        &[
            shape(&[Is("meetings.vonage.com")], &["/{digits}"]),
            shape(&[Is("meetings.vonage.com")], &["/"]).query(&["room_token"]),
        ],
    ),
    service(
        "vidyo",
        "Vidyo",
        &[shape(&[Below("platform.vidyo.io")], &["/join/*"])],
    ),
    service(
        "3cx",
        "3CX",
        // A system on its owner's own domain can't be told from any other site.
        &[shape(
            &[Below("3cx.net"), Below("3cx.us"), Below("3cx.eu")],
            &["/join/*", "/open/*", "/meet/*"],
        )],
    ),
    service(
        "mitel",
        "MiTeam Meetings",
        // Unverified path, on a host used only for calls.
        &[shape(&[Is("meet.mitel.io")], &["/*/**"])],
    ),
    service(
        "telemost",
        "Yandex Telemost",
        &[shape(
            &[Is("telemost.yandex.ru"), Is("telemost.360.yandex.ru")],
            &["/j/*", "/join/*"],
        )],
    ),
    service(
        "net2phone",
        "net2phone Huddle",
        &[shape(&[Is("huddle.net2phone.com")], &["/*"])],
    ),
    service(
        "gather",
        "Gather",
        &[
            shape(&[Is("app.v2.gather.town")], &["/m/*", "/app/*/meeting/*"]),
            shape(&[Is("app.gather.town")], &["/app/*/*"]).query(&["spawnToken", "meeting"]),
            shape(
                &[Is("app.gather.town"), Is("app.v2.gather.town")],
                &["/app/*/**"],
            )
            .confidence(Place),
        ],
    ),
    service(
        "roam",
        "Roam",
        // ro.am/someone is a page for booking or knocking, not a call.
        &[
            shape(&[Is("ro.am")], &["/join/*"]),
            shape(&[Is("ro.am")], &["/r"]).fragment("/d/"),
        ],
    ),
    service(
        "riverside",
        "Riverside",
        &[shape(
            &[Within("riverside.fm"), Within("riverside.com")],
            &["/studio/*"],
        )],
    )
    .mac_apps(&["RVS-Riverside.fm-Mac"]),
    service("tuple", "Tuple", &[shape(&[Is("tuple.app")], &["/c/*/**"])]).app_link(AppLink::Tuple),
    service(
        "coscreen",
        "CoScreen",
        // Unverified path, on a host used only for calls.
        &[shape(&[Is("join.coscreen.co")], &["/*/**"])],
    ),
    service(
        "focusmate",
        "Focusmate",
        &[shape(
            &[Is("app.focusmate.com"), Is("www.focusmate.com")],
            &["/session/*"],
        )],
    ),
    service(
        "doxy",
        "Doxy.me",
        // Unverified: a room is a name after the slash, so its own pages are ruled out.
        &[shape(&[Is("doxy.me")], &["/*"]).except(&[
            "about",
            "account",
            "blog",
            "contact",
            "customers",
            "login",
            "media",
            "pricing",
            "privacy-policy",
            "product",
            "robots.txt",
            "security",
            "sign-in",
            "sign-up",
            "site",
            "solutions",
            "support",
            "terms",
        ])],
    ),
    service(
        "simplepractice",
        "SimplePractice",
        &[shape(
            &[
                Is("video.simplepractice.com"),
                Is("video.simplepractice.eu"),
            ],
            &["/appt-*"],
        )],
    ),
    service(
        "theranest",
        "TheraNest",
        // Unverified path, on a host used only for calls.
        &[shape(&[Is("meet.thera-link.com")], &["/*/**"])],
    ),
    service(
        "securevideo",
        "SecureVideo",
        &[shape(&[Within("securevideo.com")], &["/pass/join/*"])],
    ),
    service(
        "practice-better",
        "Practice Better",
        // Unverified: the web app's address for a video session, not one from an invitation.
        &[shape(
            &[Is("my.practicebetter.io"), Is("app.practicebetter.io")],
            &["/sessions/video/*/**"],
        )],
    ),
    service(
        "psychology-today",
        "Psychology Today",
        &[
            shape(&[Is("sessions.psychologytoday.com")], &["/*"]).except(&[
                "dashboard",
                "help",
                "history",
                "settings",
            ]),
        ],
    ),
    service(
        "beacon",
        "Beacon",
        // Unverified: a room path the Beacon app leaves to the web page.
        &[shape(&[Is("beaconx.com")], &["/room/*/**"])],
    ),
    service(
        "miro",
        "Miro",
        // A call happens inside a board and has no link of its own.
        &[shape(&[Within("miro.com")], &["/app/board/*/**"]).confidence(Place)],
    ),
    service(
        "granola",
        "Granola",
        // Unverified: no link that joins a call is documented, only links to notes.
        &[shape(&[Is("notes.granola.ai")], &["/d/*", "/t/*"]).confidence(Place)],
    ),
    service(
        "discord",
        "Discord",
        &[
            shape(
                &[Within("discord.com"), Within("discordapp.com")],
                &["/channels/*/*/**", "/events/*/*", "/invite/*"],
            )
            .confidence(Place),
            shape(&[Is("discord.gg")], &["/*"]).confidence(Place),
        ],
    ),
    service(
        "skype",
        "Skype",
        &[shape(
            &[Is("join.skype.com"), Is("meet.lync.com")],
            &["/*/**"],
        )],
    ),
    service(
        "proton",
        "Proton Meet",
        &[shape(
            &[Is("meet.proton.me")],
            &["/join/id-*", "/guest/join/id-*", "/u/*/join/id-*"],
        )],
    )
    .mac_apps(&["me.proton.meet.macos"]),
    service(
        "zoho",
        "Zoho Meeting",
        &[
            shape(
                &[
                    Is("meeting.zoho.com"),
                    Is("meeting.zoho.eu"),
                    Is("meeting.zoho.in"),
                    Is("meeting.zoho.com.au"),
                ],
                &[
                    "/join/*",
                    "/meeting/join/*",
                    "/meeting/joinwebinar/*",
                    "/meeting/register/join/*",
                    "/meeting-start/*",
                    "/meeting/meeting-start/*",
                ],
            ),
            shape(&[Is("meet.zoho.com")], &["/*"]),
        ],
    )
    .mac_apps(&["com.zoho.vtouch.mac.meeting"]),
    service(
        "lark",
        "Lark",
        &[shape(
            &[Within("larksuite.com"), Within("feishu.cn")],
            &["/j/{digits}"],
        )],
    ),
    service(
        "cal-video",
        "Cal Video",
        &[shape(&[Is("app.cal.com")], &["/video/*"])],
    ),
    service("pop", "Pop", &[shape(&[Is("pop.com")], &["/j/*"])]),
];

/// The service whose call a URL joins, and how sure that is.
pub(super) fn recognize(url: &Url) -> Option<(&'static Service, Confidence)> {
    let host = url.host_str()?;
    let path: Vec<&str> = url
        .path()
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    SERVICES
        .iter()
        .flat_map(|service| service.shapes.iter().map(move |shape| (service, shape)))
        .filter(|(_, shape)| shape.matches(url, host, &path))
        .min_by_key(|(_, shape)| shape.confidence)
        .map(|(service, shape)| (service, shape.confidence))
}

impl Shape {
    fn matches(&self, url: &Url, host: &str, path: &[&str]) -> bool {
        let is_page = |name: &str| {
            self.except
                .iter()
                .any(|page| page.eq_ignore_ascii_case(name))
        };
        self.hosts.iter().any(|rule| rule.matches(host))
            && self.paths.iter().any(|pattern| fits(pattern, path))
            && !path.first().is_some_and(|first| is_page(first))
            && !host.split('.').next().is_some_and(is_page)
            && (self.query.is_empty()
                || url
                    .query_pairs()
                    .any(|(name, value)| self.query.contains(&&*name) && !value.is_empty()))
            && (self.fragment.is_empty()
                || url
                    .fragment()
                    .and_then(|fragment| fragment.strip_prefix(self.fragment))
                    .is_some_and(|rest| !rest.is_empty()))
    }
}

impl Host {
    fn matches(self, host: &str) -> bool {
        let below = |domain| {
            host.strip_suffix(domain)
                .is_some_and(|rest| rest.len() > 1 && rest.ends_with('.'))
        };
        match self {
            Host::Is(name) => host == name,
            Host::Within(domain) => host == domain || below(domain),
            Host::Below(domain) => below(domain),
            Host::Any => true,
        }
    }
}

/// Whether a path has the shape of a pattern. In a pattern, `*` is one segment, `x*` one that
/// starts with `x`, a final `**` anything more, `{digits}` a number, and `{room}` groups such
/// as `abc-def-ghi`. Letter case doesn't matter.
fn fits(pattern: &str, path: &[&str]) -> bool {
    let mut path = path.iter();
    for part in pattern.split('/').filter(|part| !part.is_empty()) {
        if part == "**" {
            return true;
        }
        let Some(&segment) = path.next() else {
            return false;
        };
        let fits = match part {
            "{digits}" => segment.bytes().all(|byte| byte.is_ascii_digit()),
            "{room}" => is_greenlight_room(segment),
            _ => match part.strip_suffix('*') {
                Some(start) => segment.get(..start.len()).is_some_and(|head| {
                    head.eq_ignore_ascii_case(start) && segment.len() > start.len()
                }),
                None => segment.eq_ignore_ascii_case(part),
            },
        };
        if !fits {
            return false;
        }
    }
    path.next().is_none()
}

/// Greenlight names a room with three or more groups of three lowercase letters or digits,
/// the first of them from the owner's name.
fn is_greenlight_room(segment: &str) -> bool {
    let groups: Vec<&str> = segment.split('-').collect();
    groups.len() >= 3
        && groups.iter().all(|group| {
            group.len() == 3
                && group
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}
