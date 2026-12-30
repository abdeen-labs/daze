import DazeFFI
import Foundation

@testable import Daze

/// Plays the browser and Google's page.
final class FakeBrowser: SignInBrowser {
    enum Answer {
        /// Comes back with this after `?`, where STATE is the state the engine asked for.
        case redirect(String)
        case fails(SignInBrowserError)
        /// The page stays open until the sign-in is canceled.
        case waits
    }

    var answer: Answer
    private(set) var opened: [URL] = []

    init(_ answer: Answer = .redirect("code=ok&state=STATE")) { self.answer = answer }

    func authenticate(at url: URL, callbackScheme: String) async throws -> URL {
        opened.append(url)
        switch answer {
        case .redirect(let query):
            let state =
                URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?
                .first { $0.name == "state" }?.value ?? ""
            return URL(
                string: "\(callbackScheme):/oauth2redirect?"
                    + query.replacing("STATE", with: state))!
        case .fails(let error): throw error
        case .waits:
            try await Task.sleep(for: .seconds(60))
            throw SignInBrowserError.canceled
        }
    }
}

/// The app with two Google accounts: `studio`, which has problems and an owned calendar that is
/// shared, and `home-google`, which needs its sign-in again.
@MainActor
struct GoogleBench {
    let engine: SampleEngine
    let browser: FakeBrowser
    let model: AppModel
    var google: GoogleAccounts { model.google }
    var commands: SettingsCommands { SettingsCommands(engine: model.engine) }

    init(
        _ answer: FakeBrowser.Answer = .redirect("code=ok&state=STATE"),
        clientID: String? = "test", withAccounts: Bool = true
    ) async {
        let context = DateContext.test()
        let now = context.date(on: Day(year: 2027, month: 1, day: 13), hour: 9)
        engine = SampleEngine(today: now, context: context, withGoogle: withAccounts)
        browser = FakeBrowser(answer)
        let defaults = UserDefaults(suiteName: "dev.abdeen.calendar.tests.google")!
        defaults.removePersistentDomain(forName: "dev.abdeen.calendar.tests.google")
        let (engine, browser) = (engine, browser)
        model = AppModel(
            engine: EngineClient { engine }, clock: SystemClock(now: now, context: context),
            defaults: defaults, google: GoogleAccounts(clientID: clientID, browser: browser))
        await model.start()
        await model.google.reload()
    }

    /// What was asked of the engine while `work` ran.
    func calls(during work: () async -> Void) async -> [SampleGoogle.Call] {
        let before = engine.googleCalls.count
        await work()
        return Array(engine.googleCalls.dropFirst(before))
    }

    func calendar(_ id: String) -> CalendarView { model.calendar(id: id)! }
}
