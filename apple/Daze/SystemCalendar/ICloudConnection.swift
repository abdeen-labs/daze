import DazeFFI
import Foundation

/// Tracks iCloud calendar authorization state and requests access when initiated by the user.
@Observable
final class ICloudConnection {
    enum State: Equatable, Sendable {
        /// System calendars disabled (tests and sample data).
        case unavailable
        case notAsked
        case connected
        /// Access granted, but no iCloud calendar account exists on this device.
        case noAccount
        /// The user denied access or granted write-only access.
        case denied
        /// Restricted by device policy.
        case restricted
    }

    private(set) var state = State.unavailable
    /// Whether iCloud appears in the accounts list (shown once requested, even if access was denied).
    var isAccountListed: Bool { state != .unavailable && state != .notAsked }
    /// Whether the system permission prompt is currently presented.
    private(set) var isAsking = false

    @ObservationIgnored private let bridge: SystemCalendarBridge?
    @ObservationIgnored private var engine: EngineClient?
    @ObservationIgnored private var watching: Task<Void, Never>?

    init(bridge: SystemCalendarBridge?) {
        self.bridge = bridge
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
        state = await Self.state(of: bridge)
    }

    /// Requests EventKit calendar access when the user chooses to connect.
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
        if await Self.state(of: bridge) != state { await changed() }
    }

    /// Requests EventKit to refresh remote iCloud changes asynchronously; updates arrive later
    /// through the store change stream.
    func fetch() async {
        guard let bridge else { return }
        await Self.fetch(with: bridge)
    }

    @concurrent private static func fetch(with bridge: SystemCalendarBridge) async {
        if bridge.access() == .full { bridge.store.fetch() }
    }

    private func changed() async {
        guard let bridge else { return }
        if state != .connected, state != .noAccount { await Self.reconnect(bridge) }
        // Notify the engine so it reloads or clears system calendars.
        _ = try? await engine?.run { try $0.systemCalendarsChanged() }
        state = await Self.state(of: bridge)
    }

    @concurrent private static func reconnect(_ bridge: SystemCalendarBridge) async {
        if bridge.access() == .full { bridge.reconnect() }
    }

    @concurrent private static func state(of bridge: SystemCalendarBridge) async -> State {
        switch bridge.access() {
        case .notDetermined: .notAsked
        case .restricted: .restricted
        case .denied, .writeOnly: .denied
        case .full: (try? bridge.hasICloudAccount()) == true ? .connected : .noAccount
        }
    }
}
