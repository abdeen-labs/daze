import DazeFFI
import Synchronization

/// Tracks calendar or reminders authorization. After access is granted, EventKit can continue
/// reporting `.notDetermined` until app restart, so an allowed request is cached as `.full`.
nonisolated final class AccessRecord: Sendable {
    private let reported: @Sendable () -> SystemAccess
    private let wasAllowed = Mutex(false)

    init(reported: @escaping @Sendable () -> SystemAccess) {
        self.reported = reported
    }

    var access: SystemAccess {
        let access = reported()
        return access == .notDetermined && wasAllowed.withLock { $0 } ? .full : access
    }

    func allow() { wasAllowed.withLock { $0 = true } }
}
