import DazeFFI
import Foundation
import Network
import os

/// The person's Google accounts, how their syncing goes, and the one place that signs in.
///
/// Everything shown comes from the engine and is read anew whenever it reports a change.
@Observable
final class GoogleAccounts {
    /// Signing in happens in the browser, so it goes on while the person looks at other pages
    /// or closes settings.
    enum SignIn: Equatable, Sendable {
        case idle
        /// The browser shows Google's page. `accountID` is the account that needs it again,
        /// or nil when adding one.
        case inBrowser(accountID: String?)
        /// Google said yes, and the account's calendars are being listed.
        case finishing(accountID: String?)
        case failed(accountID: String?, message: String)

        var isUnderWay: Bool {
            switch self {
            case .inBrowser, .finishing: true
            case .idle, .failed: false
            }
        }
    }

    /// This build has a client ID the engine accepts. Without one the app says so and offers
    /// no sign-in.
    private(set) var isConfigured = false
    private(set) var signIn = SignIn.idle
    private(set) var accounts: [AccountView] = []
    /// Accounts whose calendars are being fetched because someone asked or just signed in.
    private(set) var syncing: Set<String> = []
    /// By calendar.
    private var statuses: [String: SyncStatusView] = [:]
    private var reportedProblems: [ProblemView] = []
    /// Problems whose decision is being carried out. They are gone from the list at once.
    private var settling: Set<Int64> = []

    @ObservationIgnored private let clientID: String?
    @ObservationIgnored private let browser: (any SignInBrowser)?
    @ObservationIgnored private var engine: EngineClient?
    @ObservationIgnored private var signingIn: Task<Void, Never>?
    @ObservationIgnored private var watching: Task<Void, Never>?
    @ObservationIgnored private var reads = 0
    @ObservationIgnored private var newestRead = 0

    /// Without a client ID the rest of the app works as usual.
    init(clientID: String?, browser: (any SignInBrowser)? = nil) {
        self.clientID = clientID
        self.browser = browser
    }

    isolated deinit {
        signingIn?.cancel()
        watching?.cancel()
    }

    /// Call it right after the engine opens, before anything syncs.
    func start(engine: EngineClient) async {
        self.engine = engine
        guard let clientID else { return }
        do {
            try await engine.run { try $0.setGoogleClientId(clientId: clientID) }
            isConfigured = true
        } catch {
            Self.logger.error("DAZE_GOOGLE_CLIENT_ID isn't an installed app's client ID")
        }
    }

    /// Sends what waited and looks for changes each time `returns` yields, which is when the
    /// network is back.
    func refresh(whenever returns: AsyncStream<Void>) {
        watching?.cancel()
        watching = Task { [weak self] in
            for await _ in returns { await self?.networkReturned() }
        }
    }

    private func networkReturned() async {
        guard let engine else { return }
        for account in accounts where !account.needsSignIn {
            let id = account.id
            // A failure shows in the account.
            try? await engine.runAsync { try await $0.refreshAccount(accountId: id) }
        }
        _ = try? await engine.runAsync { try await $0.refreshDueCalendars() }
        await reload()
    }

    // MARK: What the engine has

    private struct Snapshot: Sendable {
        let accounts: [AccountView]
        let statuses: [SyncStatusView]
        let problems: [ProblemView]

        nonisolated init(_ engine: EngineClient.Engine) throws {
            accounts = try engine.accounts()
            statuses = try engine.syncStatus()
            problems = try engine.syncProblems()
        }
    }

    /// Reads everything again. A failure keeps what is shown; the next change tries again.
    func reload() async {
        guard let engine else { return }
        reads += 1
        let read = reads
        if let snapshot = try? await engine.run({ try Snapshot($0) }) { show(snapshot, read: read) }
    }

    private func show(_ snapshot: Snapshot, read: Int) {
        // Two reads can finish in the wrong order.
        guard read > newestRead else { return }
        newestRead = read
        if accounts != snapshot.accounts { accounts = snapshot.accounts }
        let statuses = Dictionary(
            snapshot.statuses.map { ($0.calendarId, $0) }, uniquingKeysWith: { first, _ in first })
        if self.statuses != statuses { self.statuses = statuses }
        if reportedProblems != snapshot.problems { reportedProblems = snapshot.problems }
    }

    func account(id: String) -> AccountView? { accounts.first { $0.id == id } }

    func status(ofCalendar id: String) -> SyncStatusView? { statuses[id] }

    func account(ofCalendar id: String) -> AccountView? {
        statuses[id]?.accountId.flatMap(account(id:))
    }

    func statuses(ofAccount id: String) -> [SyncStatusView] {
        statuses.values.filter { $0.accountId == id }
    }

    func rights(to calendar: CalendarView) -> CalendarRights {
        CalendarRights(
            calendar, status: status(ofCalendar: calendar.id),
            account: account(ofCalendar: calendar.id))
    }

    func state(of account: AccountView) -> AccountState {
        AccountState(
            account, statuses: statuses(ofAccount: account.id),
            isSyncing: syncing.contains(account.id))
    }

    /// Changes that wait for the person, oldest first.
    var problems: [ProblemView] {
        reportedProblems.filter { !settling.contains($0.id) }
    }

    func problemCount(ofAccount id: String) -> Int {
        problems.count { statuses[$0.calendarId]?.accountId == id }
    }

    // MARK: Signing in

    /// Opens Google's page in the browser. `accountID` is an account that needs it again.
    func startSignIn(accountID: String? = nil) {
        guard !signIn.isUnderWay else { return }
        signingIn = Task { await signIn(accountID: accountID) }
    }

    func cancelSignIn() {
        // Once Google has said yes there is an account, and nothing left to cancel.
        guard case .inBrowser = signIn else { return }
        signingIn?.cancel()
        signIn = .idle
    }

    /// Takes the last failure off the screen.
    func dismissSignInFailure() {
        if case .failed = signIn { signIn = .idle }
    }

    func signIn(accountID: String?) async {
        guard isConfigured, !signIn.isUnderWay, let engine, let browser else { return }
        signIn = .inBrowser(accountID: accountID)
        let account: AccountView
        do {
            let request = try await engine.run { try $0.beginGoogleSignIn(accountId: accountID) }
            guard let url = URL(string: request.url) else { throw SignInBrowserError.unavailable }
            let redirect = try await browser.authenticate(
                at: url, callbackScheme: request.callbackScheme)
            try Task.checkCancellation()
            signIn = .finishing(accountID: accountID)
            account = try await engine.runAsync {
                try await $0.completeGoogleSignIn(redirectUrl: redirect.absoluteString)
            }
        } catch {
            // Canceling showed the way out already, and another sign-in may have begun.
            guard !Task.isCancelled else { return }
            let failure = SignInFailure(error)
            signIn =
                failure == .canceled
                ? .idle : .failed(accountID: accountID, message: failure.message)
            return
        }
        if let accountID, accountID != account.id, let wanted = self.account(id: accountID)?.name {
            signIn = .failed(
                accountID: accountID,
                message: String(
                    localized: "You signed in to a different account. To sync \(wanted) again, choose that account in the browser."))
        } else {
            signIn = .idle
        }
        syncing.insert(account.id)
        await reload()
        // A calendar that can't be fetched says so itself.
        _ = try? await engine.runAsync { try await $0.refreshDueCalendars() }
        await reload()
        syncing.remove(account.id)
    }

    // MARK: Syncing

    /// Sends what waits and fetches an account's calendars now. Failures show in the account
    /// and its calendars.
    func sync(accountID: String) async {
        guard let engine, syncing.insert(accountID).inserted else { return }
        try? await engine.runAsync { try await $0.refreshAccount(accountId: accountID) }
        await reload()
        for status in statuses(ofAccount: accountID) where !status.isHidden {
            if account(id: accountID)?.needsSignIn != false { break }
            let id = status.calendarId
            try? await engine.runAsync { try await $0.refreshCalendar(calendarId: id) }
        }
        await reload()
        syncing.remove(accountID)
    }

    // MARK: Problems

    /// Carries out a decision about a problem. It leaves the list at once and comes back if
    /// the engine couldn't do it. One that Google refuses again returns with a later sync.
    @discardableResult
    func settle(
        _ id: Int64, with commands: SettingsCommands,
        _ decision: @escaping @Sendable (EngineClient.Engine) throws -> Void
    ) async -> Bool {
        settling.insert(id)
        defer { settling.remove(id) }
        guard await commands.perform(.settleProblem, decision) != nil else { return false }
        await reload()
        return true
    }

    private static let logger = Logger(subsystem: "dev.abdeen.calendar", category: "google")
}

/// Yields when the network comes back after it was gone.
nonisolated enum NetworkReturn {
    static func events() -> AsyncStream<Void> {
        AsyncStream(bufferingPolicy: .bufferingNewest(1)) { continuation in
            let monitor = NWPathMonitor()
            let task = Task {
                var wasOffline = false
                for await path in monitor {
                    let isOnline = path.status == .satisfied
                    if isOnline, wasOffline { continuation.yield() }
                    wasOffline = !isOnline
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}
