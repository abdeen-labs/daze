import DazeFFI
import Synchronization

/// This app's access to calendars or reminders. After the user allows access, EventKit can go on
/// reporting that it never asked until the app restarts, so an allowed request counts as access.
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
