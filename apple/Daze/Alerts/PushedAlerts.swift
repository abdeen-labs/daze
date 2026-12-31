import DazeFFI
import Foundation
import Observation

/// Abstraction over `UNUserNotificationCenter` for testing push alert handling.
protocol PushCenter: AnyObject {
    func permission() async -> AlertPermission
    /// Requests notification authorization on first call and waits for the user's response.
    func requestPermission() async throws
    /// Removes delivered notifications matching the given alert IDs.
    func withdraw(_ ids: [String])
}

/// Manages push-delivered alerts on iOS: registers device tokens, forwards incoming pushes to the
/// engine, and reports user notification actions back.
@Observable
final class PushedAlerts {
    /// Tapped notification payload queued for the calendar view to open.
    struct Opening: Equatable, Sendable {
        let id = UUID()
        let alert: PushedAlertView
    }

    private(set) var permission = AlertPermission.unavailable
    /// Retained until consumed by the calendar view (a tap may have launched the app).
    private(set) var opening: Opening?

    /// Surfaces delivery or response failures to the user.
    @ObservationIgnored var onFailure: (UserNotice) -> Void = { _ in }
    /// Opens the video call for an event when the user chooses "Join" on a notification.
    @ObservationIgnored var onJoin: (ConferenceView) -> Void = { _ in }

    /// Most recent push registration state sent to the server during this launch.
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

    /// `environment` specifies the APNs environment for this build's device tokens.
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
        // Register token upon joining an account and retry pending updates after syncs.
        watching = Task { [weak self, sync] in
            for await _ in Observations({ sync.state }) {
                await self?.update()
            }
        }
    }

    // MARK: Permission

    /// Prompts the user for notification permission; call only in response to an explicit tap.
    func askPermission() async {
        do {
            try await center.requestPermission()
        } catch {
            onFailure(UserNotice(error, during: .showAlerts))
        }
        await update()
    }

    // MARK: Telling the server

    /// Records the APNs device token for this launch and updates the server.
    func received(token: Data) async {
        self.token = token
        await update()
    }

    /// Refreshes notification permission and syncs token registration with the server, coalescing
    /// concurrent calls.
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
            // Reset cached server state when not an active member.
            told = nil
            return
        }
        // Keep the token registered for background sync until notifications are explicitly denied.
        let news: Told? = permission == .denied ? .removed : token.map(Told.token)
        guard let news, news != told else { return }
        do {
            switch news {
            case .token(let token): try await sync.setPushToken(token, environment: environment)
            case .removed: try await sync.removePushToken()
            }
            told = news
        } catch {
            // Retry on the next successful sync or foreground transition.
            told = nil
        }
    }

    // MARK: Pushes

    /// Handles a silent push payload. Returns whether the engine processed it.
    func received(_ push: PushPayload) async -> Bool {
        guard let result = try? await sync.handlePush(push) else { return false }
        if case .dismissed(let ids) = result { withdraw(ids) }
        return true
    }

    /// Returns whether a foreground alert push should be displayed, suppressing alerts already
    /// dismissed on another device.
    func shouldShow(_ push: PushPayload) async -> Bool {
        guard case .alert(_, let alreadyHandled)? = try? await sync.handlePush(push) else {
            return true
        }
        return !alreadyHandled
    }

    func withdraw(_ ids: [String]) { center.withdraw(ids) }

    // MARK: Answers

    /// Persists the user's notification response and triggers an immediate sync before iOS
    /// suspends the app.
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
            case .join:
                guard let conference = await call(of: alert) else {
                    opening = Opening(alert: alert)
                    return
                }
                onJoin(conference)
                try await engine.run { try $0.dismissAlert(alertId: alert.id) }
            }
            await sync.syncNow()
        } catch {
            // Tapping opens the app even if the alert payload cannot be decoded.
            guard response != .open else { return }
            onFailure(UserNotice(error, during: .answerAlert))
        }
    }

    /// Returns the event's current conference link, falling back to the pushed alert payload if unavailable locally.
    private func call(of alert: PushedAlertView) async -> ConferenceView? {
        guard let event = try? await sync.alertedEvent(alert.id),
            let detail = try? await engine.run({
                try $0.eventDetail(eventId: event.eventId, key: event.key)
            })
        else { return alert.call }
        return detail.conference
    }

    private func snooze(_ alert: PushedAlertView, untilMs: Int64) async throws {
        var event = try await sync.alertedEvent(alert.id)
        if event == nil {
            // Sync once in case the alert arrived before its event synced down.
            await sync.syncNow()
            event = try await sync.alertedEvent(alert.id)
        }
        guard let event else { throw DazeError.NotFound(message: alert.id) }
        try await engine.run {
            try $0.snoozeAlert(
                alertId: alert.id, eventId: event.eventId, key: event.key, untilMs: untilMs)
        }
    }

    /// Marks a pending notification open request as handled.
    func opened(_ one: Opening) {
        if opening == one { opening = nil }
    }
}
