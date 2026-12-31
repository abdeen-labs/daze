import Foundation
import os

/// One run that iOS grants. It lasts about 30 seconds.
protocol RefreshRun: AnyObject {
    /// `action` is called shortly before the time is up.
    func onExpiration(_ action: @escaping @MainActor () -> Void)
    /// Ends the run, after which iOS may suspend the app at once. Call it exactly once.
    func complete(success: Bool)
}

/// Abstraction over `BGTaskScheduler` for testing background refresh.
protocol RefreshScheduler: AnyObject {
    /// Sets what happens when iOS grants a run. Call it once, before the app finishes launching.
    func register(_ action: @escaping @MainActor (any RefreshRun) -> Void)
    /// Asks for one run, in place of any that was asked for before.
    func submit(earliest: Date) async throws
}

/// Refreshes the calendars and publishes alerts while the iPhone app is in the background, so
/// that an iCloud event added on another device gets its alert without Daze being opened.
///
/// iOS decides when a run happens, and grants only one for each request, so every run asks for
/// the next.
final class BackgroundRefresh {
    /// The shortest time between runs. iOS usually waits longer.
    static let interval: TimeInterval = 15 * 60

    private let scheduler: any RefreshScheduler
    private let work: () async -> Bool
    private let now: () -> Date

    /// `work` returns whether it succeeded, and only once nothing is left to do. It is canceled
    /// when the time is up.
    init(
        scheduler: any RefreshScheduler, now: @escaping () -> Date = { .now },
        work: @escaping () async -> Bool
    ) {
        self.scheduler = scheduler
        self.now = now
        self.work = work
    }

    /// Call before the app finishes launching.
    func register() {
        scheduler.register { [self] in perform($0) }
    }

    /// Asks for the next run. Call it when the app goes to the background.
    func schedule() async {
        do {
            try await scheduler.submit(earliest: now() + Self.interval)
        } catch {
            // Background App Refresh is off, or this is a simulator. The next time the app goes
            // to the background asks again.
            Self.logger.info("No background refresh: \(error, privacy: .private)")
        }
    }

    private func perform(_ run: any RefreshRun) {
        var isComplete = false
        func complete(success: Bool) {
            guard !isComplete else { return }
            isComplete = true
            run.complete(success: success)
        }
        let task = Task {
            // Started first, so that a run that expires or crashes still has a successor.
            async let scheduled: Void = schedule()
            let isDone = await work()
            await scheduled
            complete(success: isDone && !Task.isCancelled)
        }
        run.onExpiration {
            task.cancel()
            // Without waiting for `work`: iOS terminates an app that takes too long here.
            complete(success: false)
        }
    }

    private static let logger = Logger(subsystem: "dev.abdeen.calendar", category: "refresh")
}
