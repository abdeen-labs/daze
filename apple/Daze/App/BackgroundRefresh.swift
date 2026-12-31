import Foundation
import os

/// A single iOS background refresh execution window (approximately 30 seconds).
protocol RefreshRun: AnyObject {
    /// Registers a handler invoked shortly before the execution window expires.
    func onExpiration(_ action: @escaping @MainActor () -> Void)
    /// Marks the background task finished, after which iOS may suspend the app immediately.
    /// Must be called exactly once.
    func complete(success: Bool)
}

/// Abstraction over `BGTaskScheduler` for testing background refresh.
protocol RefreshScheduler: AnyObject {
    /// Registers the handler for scheduled refresh runs. Must be called once before launch completes.
    func register(_ action: @escaping @MainActor (any RefreshRun) -> Void)
    /// Submits a refresh request for `earliest`, replacing any previously pending request.
    func submit(earliest: Date) async throws
}

/// Refreshes calendars and uploads alerts while the iOS app is backgrounded so iCloud events
/// created on other devices receive alerts without launching Daze.
///
/// iOS controls actual execution timing and grants at most one run per request, so each run
/// schedules its successor.
final class BackgroundRefresh {
    /// Minimum requested interval between runs; iOS typically defers execution longer.
    static let interval: TimeInterval = 15 * 60

    private let scheduler: any RefreshScheduler
    private let work: () async -> Bool
    private let now: () -> Date

    /// `work` performs the refresh, returning true on success only after all pending work
    /// completes; its task is canceled if the background window expires.
    init(
        scheduler: any RefreshScheduler, now: @escaping () -> Date = { .now },
        work: @escaping () async -> Bool
    ) {
        self.scheduler = scheduler
        self.now = now
        self.work = work
    }

    /// Registers the background task handler; must be called before app launch completes.
    func register() {
        scheduler.register { [self] in perform($0) }
    }

    /// Schedules the next background refresh run; call when entering the background.
    func schedule() async {
        do {
            try await scheduler.submit(earliest: now() + Self.interval)
        } catch {
            // Fails when Background App Refresh is disabled or on Simulator; retried on next
            // background entry.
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
            // Schedule the next run up front so an expiration or crash still leaves a follow-up pending.
            async let scheduled: Void = schedule()
            let isDone = await work()
            await scheduled
            complete(success: isDone && !Task.isCancelled)
        }
        run.onExpiration {
            task.cancel()
            // Complete immediately without awaiting `work`; iOS terminates apps that stall in
            // expiration handlers.
            complete(success: false)
        }
    }

    private static let logger = Logger(subsystem: "dev.abdeen.calendar", category: "refresh")
}
