import DazeFFI
import Foundation
import Testing

@testable import Daze

nonisolated private let web = "https://us02web.zoom.us/j/93123456789"
nonisolated private let webURL = URL(string: web)!
nonisolated private let appURL = URL(string: "zoommtg://zoom.us/join?confno=93123456789")!

nonisolated extension ConferenceView {
    static func test(
        _ url: String = web, service: String? = "zoom", appUrl: String? = appURL.absoluteString
    ) -> ConferenceView {
        ConferenceView(url: url, label: "Zoom", service: service, appUrl: appUrl)
    }
}

@MainActor @Suite struct CallOpenerTests {
    /// What a system does with every way of opening a call that is tried on it.
    @MainActor private final class FakeSystem {
        var tried: [CallAttempt] = []
        var opensWith: [URL] = []

        /// `takes` says which attempts an app takes.
        func join(
            _ conference: ConferenceView, settings: CallSettings, hasApp: Bool = true,
            takes: @escaping (CallAttempt) -> Bool
        ) async {
            let system = CallSystem(
                canOpen: { _ in hasApp },
                open: {
                    self.tried.append($0)
                    return takes($0)
                })
            await CallOpener.join(conference, settings: settings, system: system) {
                self.opensWith.append($0)
            }
        }
    }

    private func settings() -> CallSettings {
        let name = "dev.abdeen.calendar.tests.calls"
        let defaults = UserDefaults(suiteName: name)!
        defaults.removePersistentDomain(forName: name)
        return CallSettings(defaults: defaults)
    }

    @Test func theAppOpensWhenItIsInstalled() async {
        let system = FakeSystem()
        await system.join(.test(), settings: settings()) { $0 == .appLink(appURL) }
        #expect(system.tried.last == .appLink(appURL))
        #expect(system.opensWith.isEmpty, "The browser opened as well")
    }

    @Test func theBrowserOpensWhenNoAppTakesTheCall() async {
        let system = FakeSystem()
        await system.join(.test(), settings: settings()) { _ in false }
        #expect(system.tried == CallAttempt.inOrder(for: .test(), opensApp: true) { _ in true }.dropLast())
        #expect(system.opensWith == [webURL])
    }

    @Test func anAppThatIsNotInstalledIsNotTried() async {
        let system = FakeSystem()
        await system.join(.test(), settings: settings(), hasApp: false) { _ in false }
        #expect(system.tried == [.universalLink(webURL)])
        #expect(system.opensWith == [webURL])
    }

    @Test func choosingTheBrowserKeepsAppsClosed() async {
        let settings = settings()
        settings.setOpensApp(false, for: "zoom")
        let system = FakeSystem()
        await system.join(.test(), settings: settings) { _ in true }
        #expect(system.tried == [.browser(webURL)])
        // Another service still opens its app.
        await system.join(.test(service: "teams"), settings: settings) { _ in true }
        #expect(system.tried.last != .browser(webURL))
    }

    @Test(arguments: [
        "file:///Applications/Calculator.app", "javascript:alert(1)", "https://evil.example/",
        "x-apple.systempreferences:", "zoommtg", "facetime://15555550100", "tel:15555550100",
    ])
    func onlyKnownAppsAreStarted(link: String) async {
        let system = FakeSystem()
        await system.join(.test(appUrl: link), settings: settings()) { _ in false }
        #expect(system.tried == [.universalLink(webURL)])
        #expect(system.opensWith == [webURL])
    }

    @Test func aCallWithoutAWebLinkDoesNotOpen() async {
        let system = FakeSystem()
        await system.join(.test("file:///etc/passwd"), settings: settings()) { _ in true }
        #expect(system.tried.isEmpty && system.opensWith.isEmpty)
    }

    /// Every scheme that the engine can build has to be on the app's own list.
    @Test func theAppAllowsEverySchemeOfTheEngine() {
        let schemes = callServices().compactMap(\.macScheme)
        #expect(!schemes.isEmpty)
        for scheme in schemes { #expect(AppCallLink.url(scheme + "://x") != nil, "\(scheme)") }
    }

    #if os(macOS)
        /// A browser picker claims the schemes of calling apps that aren't installed.
        @Test func aBrowserThatClaimsAnAppsSchemeIsNotTheApp() {
            let zoom = URL(filePath: "/Applications/zoom.us.app")
            let picker = URL(filePath: "/Applications/Picker.app")
            let safari = URL(filePath: "/Applications/Safari.app")
            func app(_ handlers: [URL]) -> URL? {
                InstalledCallApp.serviceApp(among: handlers, browsers: [picker, safari])
            }
            #expect(app([picker]) == nil)
            #expect(app([picker, zoom]) == zoom)
        }
    #endif

    @Test func exceptionsFollowTheSettingAndLast() {
        let name = "dev.abdeen.calendar.tests.calls"
        let settings = settings()
        #expect(settings.opensApp(for: "zoom"))
        settings.setOpensApp(false, for: "zoom")
        settings.opensApps = false
        settings.setOpensApp(true, for: "teams")
        let relaunched = CallSettings(defaults: UserDefaults(suiteName: name)!)
        #expect(!relaunched.opensApp(for: "zoom") && relaunched.opensApp(for: "teams"))
        #expect(!relaunched.opensApp(for: "webex") && !relaunched.opensApp(for: nil))
        // Choosing the same as the setting makes the service follow it again.
        relaunched.setOpensApp(false, for: "teams")
        relaunched.opensApps = true
        #expect(relaunched.opensApp(for: "teams"))
    }
}

@MainActor @Suite struct JoinCallTests {
    @Test func aCallCanBeJoinedFromTenMinutesBeforeUntilTheEnd() {
        func isJoinable(at offset: Int64) -> Bool {
            CallWindow.isJoinable(startMs: 100 * minute, endMs: 130 * minute, nowMs: offset)
        }
        #expect(!isJoinable(at: 90 * minute - 1))
        #expect(isJoinable(at: 90 * minute))
        #expect(isJoinable(at: 130 * minute - 1))
        #expect(!isJoinable(at: 130 * minute))
    }

    private func call(
        _ title: String, _ start: Int64, _ end: Int64, hasCall: Bool = true,
        rsvp: RsvpView? = nil
    ) -> OccurrenceView {
        OccurrenceView(
            id: title, eventId: title, seriesId: nil, key: "key", calendarId: "work",
            title: title, location: nil, color: "#1A73E8", startMs: start * minute,
            endMs: end * minute, allDay: nil, isRecurring: false, isOverride: false,
            status: .confirmed, isFree: false, rsvp: rsvp, hasGuests: false,
            hasConference: hasCall, hasNotes: false, canEdit: true)
    }

    @Test func joinCallPicksTheCallAboutToStartOrUnderWay() {
        let events = [
            call("Early", 0, 60), call("No call", 60, 90, hasCall: false),
            call("Declined", 60, 90, rsvp: .declined), call("Next", 60, 90),
            call("Later", 300, 330),
        ]
        func picked(at minutes: Int64) -> String? {
            AppModel.eventToJoin(from: events, nowMs: minutes * minute)?.title
        }
        #expect(picked(at: 20) == "Early")
        // "Early" is still running, but the next one is about to start.
        #expect(picked(at: 55) == "Next")
        #expect(picked(at: 85) == "Next")
        // Nothing can be joined yet, so the next one it is.
        #expect(picked(at: 120) == "Later")
        #expect(picked(at: 330) == nil)
    }

    @Test func joiningAnEventOpensItsCurrentCall() async throws {
        let model = await AppModel.started()
        var opened: [String] = []
        model.openCall = { opened.append($0.url) }
        let standup = try #require(
            model.todaysOccurrences.first { $0.title == "Team standup" })
        // With nothing selected, or an event without a call, the next call of the day.
        #expect(model.eventToJoin?.id == standup.id)
        model.selectedOccurrenceID = model.occurrences.first { !$0.hasConference }?.id
        #expect(model.eventToJoin?.id == standup.id)
        await model.join(standup)
        #expect(opened == ["https://meet.example.com/standup"])
        #expect(model.notice == nil)
    }
}
