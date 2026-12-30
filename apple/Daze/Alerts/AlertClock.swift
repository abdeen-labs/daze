import Dispatch
import Foundation

/// Clock and single-shot timer abstraction so tests can control time.
protocol AlertClock: AnyObject {
    var now: Date { get }
    /// Invokes `action` once the wall clock reaches `date`, replacing any pending timer.
    func wake(at date: Date, _ action: @escaping @MainActor () -> Void)
}

/// Live wall-clock timer that remains accurate across sleep and system clock changes.
final class WallClock: AlertClock {
    private var timer: (any DispatchSourceTimer)?
    /// Prevents App Nap from throttling the timer when no window is open, while still allowing
    /// idle system sleep.
    private var activity: (any NSObjectProtocol)?

    var now: Date { .now }

    func wake(at date: Date, _ action: @escaping @MainActor () -> Void) {
        if activity == nil {
            activity = ProcessInfo.processInfo.beginActivity(
                options: .userInitiatedAllowingIdleSystemSleep,
                reason: "Showing calendar alerts on time")
        }
        timer?.cancel()
        // Strict flag prevents the system from expanding leeway for power coalescing.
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
