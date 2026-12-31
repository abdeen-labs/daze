import DazeFFI
import SwiftUI

#if os(iOS)
    import SafariServices
#endif

/// Time window during which a call is considered joinable.
nonisolated enum CallWindow {
    private static let leadMs: Int64 = 10 * 60_000

    /// True from 10 minutes before the event starts until it ends.
    static func isJoinable(startMs: Int64, endMs: Int64, nowMs: Int64) -> Bool {
        startMs - leadMs <= nowMs && nowMs < endMs
    }
}

/// Validates custom URL schemes for native calling apps. Re-checked client-side because
/// conference links can originate from external event invitations.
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

/// Strategy for opening a conference call.
nonisolated enum CallAttempt: Equatable, Sendable {
    /// Opens using the service's custom URL scheme.
    case appLink(URL)
    /// Opens the web URL only if an installed app handles it as a universal link.
    case universalLink(URL)
    /// Opens the web URL using default system handling.
    case web(URL)
    /// Forces the web URL to open in a browser, bypassing installed apps.
    case browser(URL)

    /// Ordered fallback attempts for opening a call; always ends with `.web`.
    static func inOrder(
        for conference: ConferenceView, opensApp: Bool, canOpen: (URL) -> Bool
    ) -> [CallAttempt] {
        guard let web = WebLink.url(conference.url) else { return [] }
        guard opensApp else { return [.browser(web), .web(web)] }
        let app = AppCallLink.url(conference.appUrl).filter(canOpen).map(CallAttempt.appLink)
        #if os(macOS)
            return [app, .universalLink(web), .web(web)].compactMap(\.self)
        #else
            // Avoids requiring LSApplicationQueriesSchemes; unclaimed universal links fail and fall through.
            return [.universalLink(web), app, .web(web)].compactMap(\.self)
        #endif
    }
}

nonisolated extension Optional {
    fileprivate func filter(_ isIncluded: (Wrapped) -> Bool) -> Wrapped? {
        flatMap { isIncluded($0) ? $0 : nil }
    }
}

/// System abstraction for launching call URLs, injectable for tests.
struct CallSystem {
    /// Returns whether an installed app handles the given custom URL scheme.
    var canOpen: (URL) -> Bool
    /// Attempts to open the call; returns false if unsuccessful.
    var open: @MainActor (CallAttempt) async -> Bool
}

/// Central entry point for launching conference calls.
enum CallOpener {
    static func join(_ conference: ConferenceView, openURL: OpenURLAction) {
        Task {
            await join(conference, settings: .shared, system: .live) { openURL($0) }
        }
    }

    /// Joins a call outside a SwiftUI view context (e.g., from a notification).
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
                        // Fails silently when no installed app claims the universal link.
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

    /// Installed macOS app capable of opening calls for a conference service.
    struct InstalledCallApp: Identifiable, Equatable {
        /// The service's ID.
        let id: String
        let service: String
        /// Display name of the installed app, which may differ from the service name.
        let app: String

        /// Returns all supported call services that have an installed app, sorted by service name.
        static func all() -> [InstalledCallApp] {
            callServices()
                .compactMap { service in
                    location(of: service).map {
                        InstalledCallApp(id: service.id, service: service.name, app: name(of: $0))
                    }
                }
                .sorted { $0.service.localizedStandardCompare($1.service) == .orderedAscending }
        }

        /// Display name of the app that will handle the conference, or nil if it opens in a browser.
        static func name(for conference: ConferenceView, settings: CallSettings) -> String? {
            guard settings.opensApp(for: conference.service) else { return nil }
            if let link = AppCallLink.url(conference.appUrl), let app = app(for: link) {
                return name(of: app)
            }
            // Without a custom scheme URL, fall back to apps that claim the service's web links.
            guard let id = conference.service,
                let service = callServices().first(where: { $0.id == id })
            else { return nil }
            return appClaimingLinks(of: service).map(name(of:))
        }

        /// Returns the non-browser app registered for a custom scheme URL.
        fileprivate static func app(for link: URL) -> URL? {
            serviceApp(
                among: NSWorkspace.shared.urlsForApplications(toOpen: link),
                browsers: NSWorkspace.shared.urlsForApplications(toOpen: anyPage))
        }

        /// Filters out browser-router apps that register calling schemes alongside HTTP/HTTPS,
        /// ensuring they receive the web URL instead of a custom scheme link.
        static func serviceApp(among handlers: [URL], browsers: [URL]) -> URL? {
            handlers.first { !browsers.contains($0) }
        }

        fileprivate static var browser: URL? {
            NSWorkspace.shared.urlForApplication(toOpen: anyPage)
        }

        /// Generic HTTPS URL used to query installed web browsers.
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
                    // Presenting SFSafariViewController prevents iOS from routing the URL to a native app via universal links.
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
