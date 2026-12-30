import DazeFFI
import Foundation
import Network
import os

/// Manages connected Google accounts, sync state, and sign-in.
///
/// State is reloaded from the engine whenever it reports a change.
@Observable
final class GoogleAccounts {
    /// Sign-in runs in the browser and continues if the user switches views or closes Settings.
    enum SignIn: Equatable, Sendable {
        case idle
        /// Browser is showing Google's sign-in page. `accountID` is non-nil when re-authenticating.
        case inBrowser(accountID: String?)
        /// Sign-in succeeded; fetching the account's calendars.
        case finishing(accountID: String?)
        case failed(accountID: String?, message: String)

        var isUnderWay: Bool {
            switch self {
            case .inBrowser, .finishing: true
            case .idle, .failed: false
            }
        }
    }

    /// Whether this build has a valid Google OAuth client ID.
    private(set) var isConfigured = false
    private(set) var signIn = SignIn.idle
    private(set) var accounts: [AccountView] = []
    /// Account IDs currently syncing.
    private(set) var syncing: Set<String> = []
    /// Sync status keyed by calendar ID.
    private var statuses: [String: SyncStatusView] = [:]
    private var reportedProblems: [ProblemView] = []
    /// Issue IDs currently being resolved; hidden from the list immediately.
    private var settling: Set<Int64> = []

    @ObservationIgnored private let clientID: String?
    @ObservationIgnored private let browser: (any SignInBrowser)?
    @ObservationIgnored private var engine: EngineClient?
    @ObservationIgnored private var signingIn: Task<Void, Never>?
    @ObservationIgnored private var watching: Task<Void, Never>?
    @ObservationIgnored private var reads = 0
    @ObservationIgnored private var newestRead = 0

    /// Without a client ID, Google features are disabled while the rest of the app works normally.
    init(clientID: String?, browser: (any SignInBrowser)? = nil) {
        self.clientID = clientID
        self.browser = browser
    }

    isolated deinit {
        signingIn?.cancel()
        watching?.cancel()
    }

    /// Configures the Google client ID right after the engine opens, before syncing.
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

    /// Flushes pending changes and refreshes accounts whenever `returns` yields (network restored).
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
            // Failures surface in the account status.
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

    /// Reloads accounts, sync statuses, and issues. Keeps existing state on failure.
    func reload() async {
        guard let engine else { return }
        reads += 1
        let read = reads
        if let snapshot = try? await engine.run({ try Snapshot($0) }) { show(snapshot, read: read) }
    }

    private func show(_ snapshot: Snapshot, read: Int) {
        // Ignore stale reads that finish out of order.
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

    /// Unresolved sync issues, oldest first.
    var problems: [ProblemView] {
        reportedProblems.filter { !settling.contains($0.id) }
    }

    func problemCount(ofAccount id: String) -> Int {
        problems.count { statuses[$0.calendarId]?.accountId == id }
    }

    // MARK: Signing in

    /// Opens Google's sign-in page. Pass `accountID` to re-authenticate an existing account.
    func startSignIn(accountID: String? = nil) {
        guard !signIn.isUnderWay else { return }
        signingIn = Task { await signIn(accountID: accountID) }
    }

    func cancelSignIn() {
        // Once Google has redirected back, sign-in can no longer be canceled.
        guard case .inBrowser = signIn else { return }
        signingIn?.cancel()
        signIn = .idle
    }

    /// Clears the current sign-in error banner.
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
            // Cancellation already reset state, and another sign-in may have started.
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
                    localized: "Signed in to a different account. Sign in with \(wanted) to resume syncing."))
        } else {
            signIn = .idle
        }
        syncing.insert(account.id)
        await reload()
        // Per-calendar failures surface on the affected calendar.
        _ = try? await engine.runAsync { try await $0.refreshDueCalendars() }
        await reload()
        syncing.remove(account.id)
    }

    // MARK: Syncing

    /// Pushes pending changes and refreshes all visible calendars for an account.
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

    /// Applies a resolution to a sync issue, removing it immediately and restoring it on failure.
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

/// Yields whenever network connectivity returns after being offline.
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
