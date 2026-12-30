import DazeFFI
import Foundation

/// Whether Daze can see the person's iCloud calendars, and the one place that asks.
@Observable
final class ICloudConnection {
    enum State: Equatable, Sendable {
        /// Runs without the system's calendars, as tests and sample data do.
        case unavailable
        case notAsked
        case connected
        /// Daze may look, but this device has no iCloud account with calendars.
        case noAccount
        /// The person said no, or only allowed adding events.
        case denied
        /// A policy on this device decided.
        case restricted
    }

    private(set) var state = State.unavailable
    /// The system's request is on screen.
    private(set) var isAsking = false

    @ObservationIgnored private let bridge: SystemCalendarBridge?
    @ObservationIgnored private var engine: EngineClient?
    @ObservationIgnored private var watching: Task<Void, Never>?

    init(bridge: SystemCalendarBridge?) {
        self.bridge = bridge
    }

    isolated deinit { watching?.cancel() }

    /// Follows changes from now on. Never asks for access.
    func start(engine: EngineClient) async {
        guard let bridge, watching == nil else { return }
        self.engine = engine
        let changes = bridge.store.changes
        watching = Task { [weak self] in
            for await _ in changes {
                await self?.changed()
                // A sync reports many changes in a row. The stream keeps one of those that
                // arrive in the meantime.
                try? await Task.sleep(for: .milliseconds(300))
            }
        }
        state = await Self.state(of: bridge)
    }

    /// Asks the person for access to their calendars. Call it only when they chose to connect.
    func connect() async {
        guard let bridge, state == .notAsked, !isAsking else { return }
        isAsking = true
        await bridge.store.requestAccess()
        isAsking = false
        await changed()
    }

    /// The person may have changed the answer in System Settings.
    func recheck() async {
        guard let bridge, state != .unavailable else { return }
        if await Self.state(of: bridge) != state { await changed() }
    }

    private func changed() async {
        guard let bridge else { return }
        // The engine tells the app what to reload. If it can't read them, it has none.
        _ = try? await engine?.run { try $0.systemCalendarsChanged() }
        state = await Self.state(of: bridge)
    }

    @concurrent private static func state(of bridge: SystemCalendarBridge) async -> State {
        switch bridge.access() {
        case .notDetermined: .notAsked
        case .restricted: .restricted
        case .denied, .writeOnly: .denied
        case .full: (try? bridge.calendars()) == nil ? .noAccount : .connected
        }
    }
}
