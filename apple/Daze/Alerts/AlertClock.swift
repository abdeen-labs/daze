import Dispatch
import Foundation

/// The time of day and one wake-up call. A protocol so tests can move time.
protocol AlertClock: AnyObject {
    var now: Date { get }
    /// Calls `action` once the wall clock reaches `date`, replacing any earlier request.
    func wake(at date: Date, _ action: @escaping @MainActor () -> Void)
}

/// The real clock. The timer follows the wall clock rather than uptime, so it is right after
/// sleep (it fires on waking when its time has passed) and after the clock is changed.
final class WallClock: AlertClock {
    private var timer: (any DispatchSourceTimer)?
    /// Keeps App Nap from delaying the timer while Daze has no window. It doesn't keep the
    /// Mac awake.
    private var activity: (any NSObjectProtocol)?

    var now: Date { .now }

    func wake(at date: Date, _ action: @escaping @MainActor () -> Void) {
        if activity == nil {
            activity = ProcessInfo.processInfo.beginActivity(
                options: .userInitiatedAllowingIdleSystemSleep,
                reason: "Showing calendar alerts on time")
        }
        timer?.cancel()
        // Strict: the system may not stretch the leeway to save power.
        let timer = DispatchSource.makeTimerSource(flags: .strict, queue: .main)
        let seconds = date.timeIntervalSince1970.rounded(.down)
        let fraction = date.timeIntervalSince1970 - seconds
        timer.schedule(
            wallDeadline: DispatchWallTime(
                timespec: timespec(tv_sec: Int(seconds), tv_nsec: Int(fraction * 1e9))),
            leeway: .milliseconds(100))
        timer.setEventHandler { action() }
        timer.activate()
        self.timer = timer
    }

    isolated deinit {
        timer?.cancel()
        if let activity { ProcessInfo.processInfo.endActivity(activity) }
    }
}
