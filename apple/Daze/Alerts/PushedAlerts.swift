import DazeFFI
import Foundation
import Observation

/// The system's side of alerts that the server sends. A protocol so that what `PushedAlerts`
/// decides is tested without the system's notification center.
protocol PushCenter: AnyObject {
    func permission() async -> AlertPermission
    /// Shows the system's permission request the first time. Returns once it is answered.
    func requestPermission() async throws
    /// Takes delivered notifications away. Their identifiers are the IDs of their alerts.
    func withdraw(_ ids: [String])
}

/// Alerts on iPhone. The server sends every one of them, so nothing here plans or posts any:
/// this tells the server where to send them, passes pushes to the engine, and carries the
/// person's answers back.
///
/// The engine is told about a push before anything is done with it, because it may know the
/// alert already, or not yet.
@Observable
final class PushedAlerts {
    /// An alert whose notification was tapped, for the calendar to open. Each tap is new.
    struct Opening: Equatable, Sendable {
        let id = UUID()
        let alert: PushedAlertView
    }

    private(set) var permission = AlertPermission.unavailable
    /// Stays until the calendar takes it, because a tap can be what launched Daze.
    private(set) var opening: Opening?

    /// Tells the person about a failure.
    @ObservationIgnored var onFailure: (UserNotice) -> Void = { _ in }

    /// What the server was last told about this device during this launch.
    private enum Told: Equatable {
        case token(Data)
        case removed
    }

    @ObservationIgnored private let engine: EngineClient
    @ObservationIgnored private let sync: SyncModel
    @ObservationIgnored private let center: any PushCenter
    @ObservationIgnored private let environment: PushEnvironmentView
    @ObservationIgnored private let now: () -> Date
    @ObservationIgnored private var token: Data?
    @ObservationIgnored private var told: Told?
    @ObservationIgnored private var needsUpdate = false
    @ObservationIgnored private var updating: Task<Void, Never>?
    @ObservationIgnored private var watching: Task<Void, Never>?

    /// `environment` is the push service that this build's tokens belong to.
    init(
        engine: EngineClient, sync: SyncModel, center: any PushCenter,
        environment: PushEnvironmentView, now: @escaping () -> Date = { .now }
    ) {
        self.engine = engine
        self.sync = sync
        self.center = center
        self.environment = environment
        self.now = now
    }

    isolated deinit { watching?.cancel() }

    /// Called once, after sync has started.
    func start() {
        guard watching == nil else { return }
        // Joining an account calls for the token, and a sync that worked for whatever couldn't
        // be sent before.
        watching = Task { [weak self, sync] in
            for await _ in Observations({ sync.state }) {
                await self?.update()
            }
        }
    }

    // MARK: Permission

    /// Only from a tap: the system asks a single time.
    func askPermission() async {
        do {
            try await center.requestPermission()
        } catch {
            onFailure(UserNotice(error, during: .showAlerts))
        }
        await update()
    }

    // MARK: Telling the server

    /// The system gave this launch its token.
    func received(token: Data) async {
        self.token = token
        await update()
    }

    /// Reads the permission again and brings the server up to date. Calls that come meanwhile
    /// become one more round.
    func update() async {
        needsUpdate = true
        if updating == nil {
            updating = Task {
                while needsUpdate {
                    needsUpdate = false
                    await tellServer()
                }
                updating = nil
            }
        }
        await updating?.value
    }

    private func tellServer() async {
        let current = await center.permission()
        if permission != current { permission = current }
        guard sync.state.phase == .member, !sync.state.isOut else {
            // Another account knows nothing of this device.
            told = nil
            return
        }
        // Without an answer yet the token is still good for syncing in the background.
        let news: Told? = permission == .denied ? .removed : token.map(Told.token)
        guard let news, news != told else { return }
        do {
            switch news {
            case .token(let token): try await sync.setPushToken(token, environment: environment)
            case .removed: try await sync.removePushToken()
            }
            told = news
        } catch {
            // The next sync that works, or coming back to the app, tries again.
            told = nil
        }
    }

    // MARK: Pushes

    /// A push without a notification. Returns whether the engine could use it.
    func received(_ push: PushPayload) async -> Bool {
        guard let result = try? await sync.handlePush(push) else { return false }
        if case .dismissed(let ids) = result { withdraw(ids) }
        return true
    }

    /// Whether to show an alert that came while Daze is in front. One that was dismissed on
    /// another device in the meantime isn't shown.
    func shouldShow(_ push: PushPayload) async -> Bool {
        guard case .alert(_, let alreadyHandled)? = try? await sync.handlePush(push) else {
            return true
        }
        return !alreadyHandled
    }

    func withdraw(_ ids: [String]) { center.withdraw(ids) }

    // MARK: Answers

    /// Returns once the answer is stored, and sent if the server can be reached: the system may
    /// suspend Daze right after.
    func respond(_ response: AlertResponse, to push: PushPayload) async {
        do {
            guard case .alert(let alert, _) = try await sync.handlePush(push) else { return }
            switch response {
            case .open:
                opening = Opening(alert: alert)
                return
            case .dismiss:
                try await engine.run { try $0.dismissAlert(alertId: alert.id) }
            case .snooze(let minutes):
                try await snooze(alert, untilMs: now().ms + Int64(minutes) * 60_000)
            case .snoozeUntilStart:
                guard case .timed(let startMs, _) = alert.time else { return }
                try await snooze(alert, untilMs: max(startMs, now().ms))
            }
            await sync.syncNow()
        } catch {
            // A tap opened Daze, and its calendar is there even if the alert can't be read.
            guard response != .open else { return }
            onFailure(UserNotice(error, during: .answerAlert))
        }
    }

    private func snooze(_ alert: PushedAlertView, untilMs: Int64) async throws {
        var event = try await sync.alertedEvent(alert.id)
        if event == nil {
            // The alert can be here before its event.
            await sync.syncNow()
            event = try await sync.alertedEvent(alert.id)
        }
        guard let event else { throw DazeError.NotFound(message: alert.id) }
        try await engine.run {
            try $0.snoozeAlert(
                alertId: alert.id, eventId: event.eventId, key: event.key, untilMs: untilMs)
        }
    }

    /// The calendar has taken care of it.
    func opened(_ one: Opening) {
        if opening == one { opening = nil }
    }
}
