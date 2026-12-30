import DazeFFI
import Foundation

/// Tracks authorization for reminders and requests access when initiated by the user. It is
/// separate from the one for calendars.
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

    /// Without a bridge the state stays as it is given, which is how sample data counts as
    /// connected.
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
        guard let bridge, state != .unavailable else { return }
        if Self.state(of: bridge) != state { await changed() }
    }

    private func changed() async {
        guard let bridge else { return }
        state = Self.state(of: bridge)
        // The engine then reads the reminders again, or drops them.
        _ = try? await engine?.runReminders { $0.systemRemindersChanged() }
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
