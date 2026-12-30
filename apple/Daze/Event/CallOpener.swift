import DazeFFI
import SwiftUI

#if os(iOS)
    import SafariServices
#endif

/// When Daze offers to join a call from a list of events.
nonisolated enum CallWindow {
    private static let leadMs: Int64 = 10 * 60_000

    /// True from 10 minutes before the event starts until it ends.
    static func isJoinable(startMs: Int64, endMs: Int64, nowMs: Int64) -> Bool {
        startMs - leadMs <= nowMs && nowMs < endMs
    }
}

/// Links that open a call in the service's app. The engine builds them, and this list decides
/// once more which apps may be started, because the call comes from someone else's event.
nonisolated enum AppCallLink {
    static let schemes: Set<String> = [
        "jitsi-meet", "msteams", "sgnl", "slack", "tuple", "zoommtg", "zoomus",
    ]

    static func url(_ text: String?) -> URL? {
        guard let url = text.flatMap({ URL(string: $0) }), let scheme = url.scheme?.lowercased(),
            schemes.contains(scheme)
        else { return nil }
        return url
    }
}

/// One way to open a call.
nonisolated enum CallAttempt: Equatable, Sendable {
    /// The service's own scheme.
    case appLink(URL)
    /// The web link, if an installed app has claimed the service's links.
    case universalLink(URL)
    /// The web link, as any link opens.
    case web(URL)
    /// The web link, in the browser even if an app has claimed it.
    case browser(URL)

    /// What to try for a call, in order. The last one always leads somewhere.
    static func inOrder(
        for conference: ConferenceView, opensApp: Bool, canOpen: (URL) -> Bool
    ) -> [CallAttempt] {
        guard let web = WebLink.url(conference.url) else { return [] }
        guard opensApp else { return [.browser(web), .web(web)] }
        let app = AppCallLink.url(conference.appUrl).filter(canOpen).map(CallAttempt.appLink)
        #if os(macOS)
            return [app, .universalLink(web), .web(web)].compactMap(\.self)
        #else
            // Asking first whether an app is there would mean declaring its scheme, while a
            // link that no app takes just fails.
            return [.universalLink(web), app, .web(web)].compactMap(\.self)
        #endif
    }
}

nonisolated extension Optional {
    fileprivate func filter(_ isIncluded: (Wrapped) -> Bool) -> Wrapped? {
        flatMap { isIncluded($0) ? $0 : nil }
    }
}

/// The parts of the system that open calls. Tests replace them, so that they start no app.
struct CallSystem {
    /// Whether an app is installed for a link with its own scheme.
    var canOpen: (URL) -> Bool
    /// Returns false if nothing opened.
    var open: @MainActor (CallAttempt) async -> Bool
}

/// The only place that opens a call, and the only one that may start another app.
enum CallOpener {
    static func join(_ conference: ConferenceView, openURL: OpenURLAction) {
        Task {
            await join(conference, settings: .shared, system: .live) { openURL($0) }
        }
    }

    /// Joins from outside a view, such as from a notification.
    static func join(_ conference: ConferenceView) {
        Task {
            await join(conference, settings: .shared, system: .live) { url in
                #if os(macOS)
                    NSWorkspace.shared.open(url)
                #else
                    UIApplication.shared.open(url)
                #endif
            }
        }
    }

    static func join(
        _ conference: ConferenceView, settings: CallSettings, system: CallSystem,
        openWeb: (URL) -> Void
    ) async {
        let attempts = CallAttempt.inOrder(
            for: conference, opensApp: settings.opensApp(for: conference.service),
            canOpen: system.canOpen)
        for attempt in attempts {
            if case .web(let url) = attempt {
                openWeb(url)
                return
            }
            if await system.open(attempt) { return }
        }
    }
}

#if os(macOS)
    extension CallSystem {
        static let live = CallSystem(
            canOpen: { InstalledCallApp.app(for: $0) != nil },
            open: { attempt in
                let workspace = NSWorkspace.shared
                let configuration = NSWorkspace.OpenConfiguration()
                do {
                    switch attempt {
                    case .appLink(let url):
                        guard let app = InstalledCallApp.app(for: url) else { return false }
                        _ = try await workspace.open(
                            [url], withApplicationAt: app, configuration: configuration)
                    case .web(let url):
                        _ = try await workspace.open(url, configuration: configuration)
                    case .universalLink(let url):
                        // Fails without a word when no app has claimed the link.
                        configuration.requiresUniversalLinks = true
                        configuration.promptsUserIfNeeded = false
                        _ = try await workspace.open(url, configuration: configuration)
                    case .browser(let url):
                        guard let browser = InstalledCallApp.browser else { return false }
                        _ = try await workspace.open(
                            [url], withApplicationAt: browser, configuration: configuration)
                    }
                    return true
                } catch {
                    return false
                }
            })
    }

    /// An installed app that opens a service's calls.
    struct InstalledCallApp: Identifiable, Equatable {
        /// The service's ID.
        let id: String
        let service: String
        /// The app's name, which can differ from the service's.
        let app: String

        /// Every service with an installed app, by name.
        static func all() -> [InstalledCallApp] {
            callServices()
                .compactMap { service in
                    location(of: service).map {
                        InstalledCallApp(id: service.id, service: service.name, app: name(of: $0))
                    }
                }
                .sorted { $0.service.localizedStandardCompare($1.service) == .orderedAscending }
        }

        /// The name of the app that a call opens in, or nil for the browser.
        static func name(for conference: ConferenceView, settings: CallSettings) -> String? {
            guard settings.opensApp(for: conference.service) else { return nil }
            if let link = AppCallLink.url(conference.appUrl), let app = app(for: link) {
                return name(of: app)
            }
            // Without an app link, only an app that claims the web link can open it.
            guard let id = conference.service,
                let service = callServices().first(where: { $0.id == id })
            else { return nil }
            return appClaimingLinks(of: service).map(name(of:))
        }

        /// The app that takes a link with its own scheme.
        fileprivate static func app(for link: URL) -> URL? {
            serviceApp(
                among: NSWorkspace.shared.urlsForApplications(toOpen: link),
                browsers: NSWorkspace.shared.urlsForApplications(toOpen: anyPage))
        }

        /// An app that picks a browser for each link also claims the schemes of calling apps,
        /// whether they are installed or not. It gets the web link instead, as the browser.
        static func serviceApp(among handlers: [URL], browsers: [URL]) -> URL? {
            handlers.first { !browsers.contains($0) }
        }

        fileprivate static var browser: URL? {
            NSWorkspace.shared.urlForApplication(toOpen: anyPage)
        }

        /// A web address that no app claims, to ask which browsers there are.
        private static let anyPage = URL(string: "https://example.com")!

        private static func location(of service: CallServiceView) -> URL? {
            let byScheme = service.macScheme
                .flatMap { AppCallLink.url($0 + "://") }
                .flatMap(app(for:))
            return byScheme ?? appClaimingLinks(of: service)
        }

        private static func appClaimingLinks(of service: CallServiceView) -> URL? {
            service.macApps.lazy
                .compactMap(NSWorkspace.shared.urlForApplication(withBundleIdentifier:)).first
        }

        private static func name(of app: URL) -> String {
            let name = FileManager.default.displayName(atPath: app.path(percentEncoded: false))
            return name.hasSuffix(".app") ? String(name.dropLast(4)) : name
        }
    }
#else
    extension CallSystem {
        static let live = CallSystem(
            canOpen: { _ in true },
            open: { attempt in
                switch attempt {
                case .appLink(let url), .web(let url):
                    return await UIApplication.shared.open(url)
                case .universalLink(let url):
                    return await UIApplication.shared.open(
                        url, options: [.universalLinksOnly: true])
                case .browser(let url):
                    // Opening the link any other way lets iOS hand it to the app.
                    guard let presenter = frontController else { return false }
                    presenter.present(SFSafariViewController(url: url), animated: true)
                    return true
                }
            })

        private static var frontController: UIViewController? {
            let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
            let scene = scenes.first { $0.activationState == .foregroundActive } ?? scenes.first
            var front = scene?.keyWindow?.rootViewController
            while let next = front?.presentedViewController, !next.isBeingDismissed { front = next }
            return front
        }
    }
#endif
