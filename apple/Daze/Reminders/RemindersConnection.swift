import DazeFFI
import Foundation

/// Tracks Reminders authorization state and initiates user-triggered access requests,
/// independent of Calendar authorization.
@Observable
final class RemindersConnection {
    enum State: Equatable, Sendable {
        /// Reminders disabled (tests and previews).
        case unavailable
        case notAsked
        case connected
        case denied
        /// Restricted by device policy.
        case restricted
    }

    private(set) var state: State
    /// Whether the system permission prompt is currently presented.
    private(set) var isAsking = false

    @ObservationIgnored private let bridge: SystemReminderBridge?
    @ObservationIgnored private var engine: EngineClient?
    @ObservationIgnored private var watching: Task<Void, Never>?

    /// With a nil bridge, `state` stays fixed at the initial value (used for previews and tests).
    init(bridge: SystemReminderBridge?, state: State = .unavailable) {
        self.bridge = bridge
        self.state = state
    }

    isolated deinit { watching?.cancel() }

    /// Observes EventKit changes without prompting for access.
    func start(engine: EngineClient) async {
        guard let bridge, watching == nil else { return }
        self.engine = engine
        let changes = bridge.store.changes
        watching = Task { [weak self] in
            for await _ in changes {
                await self?.changed()
                // Debounce rapid change bursts during sync.
                try? await Task.sleep(for: .milliseconds(300))
            }
        }
        state = Self.state(of: bridge)
    }

    /// Requests access to reminders when the user chooses to connect.
    func connect() async {
        guard let bridge, state == .notAsked, !isAsking else { return }
        isAsking = true
        await bridge.store.requestAccess()
        isAsking = false
        await changed()
    }

    /// Rechecks authorization state after a change in System Settings.
    func recheck() async {
        // While the permission prompt is active, `connect()` handles the result.
        guard let bridge, state != .unavailable, !isAsking else { return }
        if Self.state(of: bridge) != state { await changed() }
    }

    private func changed() async {
        guard let bridge else { return }
        let isNew = state != .connected && bridge.access() == .full
        state = Self.state(of: bridge)
        // Notify the engine to reload reminders or clear them if access was revoked.
        _ = try? await engine?.runReminders {
            if isNew { bridge.reconnect() }
            $0.systemRemindersChanged()
        }
    }

    private static func state(of bridge: SystemReminderBridge) -> State {
        switch bridge.access() {
        case .notDetermined: .notAsked
        case .restricted: .restricted
        case .denied, .writeOnly: .denied
        case .full: .connected
        }
    }
}
