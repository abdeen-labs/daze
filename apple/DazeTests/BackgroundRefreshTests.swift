import DazeFFI
import EventKit
import Foundation
import Synchronization
import Testing

@testable import Daze

#if os(iOS)
    import UIKit
#endif

/// Test double that triggers background refresh runs on demand.
@MainActor private final class FakeRefreshScheduler: RefreshScheduler {
    struct Refused: Error {}

    var refuses = false
    private(set) var submitted: [Date] = []
    private var action: (@MainActor (any RefreshRun) -> Void)?

    func register(_ action: @escaping @MainActor (any RefreshRun) -> Void) { self.action = action }

    func submit(earliest: Date) async throws {
        if refuses { throw Refused() }
        submitted.append(earliest)
    }

    func grant() throws -> FakeRun {
        let run = FakeRun()
        let action = try #require(action)
        action(run)
        return run
    }
}

@MainActor private final class FakeRun: RefreshRun {
    private(set) var completions: [Bool] = []
    private var expiration: (@MainActor () -> Void)?

    func onExpiration(_ action: @escaping @MainActor () -> Void) { expiration = action }
    func complete(success: Bool) { completions.append(success) }

    func expire() { expiration?() }

    func isOver() async -> Bool { await eventually { !self.completions.isEmpty } }
}

/// Async task stub that remains active until the test finishes it.
@MainActor private final class Work {
    private(set) var isRunning = false
    private(set) var wasCanceled = false
    private var end: CheckedContinuation<Bool, Never>?

    func run() async -> Bool {
        isRunning = true
        defer { isRunning = false }
        return await withTaskCancellationHandler {
            await withCheckedContinuation { end = $0 }
        } onCancel: {
            Task { @MainActor in self.wasCanceled = true }
        }
    }

    func finish(_ success: Bool) {
        end?.resume(returning: success)
        end = nil
    }
}

@MainActor private func eventually(_ condition: () -> Bool) async -> Bool {
    for _ in 0..<200 {
        if condition() { return true }
        try? await Task.sleep(for: .milliseconds(10))
    }
    return false
}

@MainActor struct BackgroundRefreshTests {
    private let scheduler = FakeRefreshScheduler()
    private let work = Work()
    private let now = Date(timeIntervalSince1970: 1_800_000_000)

    private func start() -> BackgroundRefresh {
        let refresh = BackgroundRefresh(scheduler: scheduler, now: { [now] in now }) {
            [work] in await work.run()
        }
        refresh.register()
        return refresh
    }

    /// Each iOS background refresh request grants a single run, so every run must schedule the next.
    @Test(arguments: [true, false])
    func aRunLastsAsLongAsTheWorkAndAsksForTheNext(success: Bool) async throws {
        _ = start()
        let run = try scheduler.grant()
        #expect(await eventually { work.isRunning && scheduler.submitted.count == 1 })
        #expect(scheduler.submitted.allSatisfy { $0 > now })
        #expect(run.completions.isEmpty)
        work.finish(success)
        #expect(await run.isOver())
        #expect(run.completions == [success])
        #expect(scheduler.submitted.count == 1)
    }

    @Test func aRunWithoutTimeLeftEndsAtOnceAndOnlyOnce() async throws {
        _ = start()
        let run = try scheduler.grant()
        #expect(await eventually { work.isRunning })
        run.expire()
        #expect(run.completions == [false])
        #expect(await eventually { work.wasCanceled })
        #expect(scheduler.submitted.count == 1)
        // Engine work is non-preemptive and may finish after expiration.
        work.finish(true)
        #expect(await eventually { !work.isRunning })
        try await Task.sleep(for: .milliseconds(50))
        #expect(run.completions == [false])
    }

    @Test func aRefusedRequestDoesNotStopTheRefresh() async throws {
        scheduler.refuses = true
        let refresh = start()
        await refresh.schedule()
        let run = try scheduler.grant()
        #expect(await eventually { work.isRunning })
        work.finish(true)
        #expect(await run.isOver())
        #expect(run.completions == [true])
    }

    #if os(iOS)
        /// iOS silently refuses background refresh runs if the task identifier or Info.plist mode is misconfigured.
        @Test func theAppMayRunTheTaskItAsksFor() throws {
            let id = try #require(Bundle.main.bundleIdentifier)
            #expect(SystemRefreshScheduler.identifier == "\(id).refresh")
            let modes = Bundle.main.object(forInfoDictionaryKey: "UIBackgroundModes") as? [String]
            #expect(modes?.contains("fetch") == true)
        }

        @Test func automatedRunsDoNotRefresh() {
            let delegate = PhoneAppDelegate()
            _ = delegate.application(.shared, didFinishLaunchingWithOptions: nil)
            #expect(delegate.refresh == nil)
        }
    #endif
}

/// Integration tests for `AppModel.refreshInBackground()` using a temporary real engine for
/// system calendar checks and the sample engine for account sync.
@MainActor struct RefreshInBackgroundTests {
    private let home = FakeCalendar("home", "Home")
    private let store: FakeEventStore
    private let engine: TemporaryEngine

    init() throws {
        store = FakeEventStore(accounts: [FakeAccount(.calDAV, "iCloud", [home])])
        engine = try TemporaryEngine()
        try engine.engine.setSystemCalendars(store: SystemCalendarBridge(store: store))
    }

    private func model(_ client: EngineClient? = nil) -> AppModel {
        let context = DateContext.test()
        let now = context.date(on: Day(year: 2027, month: 1, day: 13), hour: 8)
        let defaults = UserDefaults(suiteName: "dev.abdeen.calendar.tests.refresh")!
        defaults.removePersistentDomain(forName: "dev.abdeen.calendar.tests.refresh")
        return AppModel(
            engine: client ?? engine.client, clock: SystemClock(now: now, context: context),
            defaults: defaults,
            iCloud: ICloudConnection(bridge: SystemCalendarBridge(store: store)))
    }

    private var titles: [String] {
        get throws {
            let day = DateContext.test().date(on: Day(year: 2027, month: 1, day: 13), hour: 0)
            return try engine.engine.occurrences(startMs: day.ms, endMs: day.ms + 24 * hour)
                .map(\.title)
        }
    }

    /// EventKit does not deliver change notifications for updates that occurred while suspended.
    @Test func findsAnEventThatTheSystemDidNotReport() async throws {
        let model = model()
        await model.start()
        #expect(try titles.isEmpty)
        store.eventList = [.hour("a", "Dentist", in: home, at: 9)]
        #expect(try titles.isEmpty)
        #expect(await model.refreshInBackground())
        #expect(try titles == ["Dentist"])
        #expect(store.fetches == 1)
    }

    @Test func neverAsksForCalendarAccess() async {
        store.access = .notDetermined
        #expect(await model().refreshInBackground())
        #expect(store.requests == 0)
        #expect(store.fetches == 0)
    }

    /// Before the first unlock after a restart, neither the database nor the Keychain can be read.
    @Test func aLockedPhoneFailsQuietlyAndTheNextRunTriesAgain() async {
        let isLocked = Mutex(true)
        let model = model(
            EngineClient { [engine = engine.engine] in
                if isLocked.withLock({ $0 }) { throw DazeError.Internal(message: "locked") }
                return engine
            })
        #expect(await !model.refreshInBackground())
        #expect(model.notice == nil)
        isLocked.withLock { $0 = false }
        #expect(await model.refreshInBackground())
        #expect(model.phase == .ready)
    }

    /// When iOS launches the app for a background refresh, `refreshInBackground()` may overlap with `start()`.
    @Test func waitsForAStartThatIsUnderWay() async {
        let model = model(
            EngineClient { [engine = engine.engine] in
                Thread.sleep(forTimeInterval: 0.2)
                return engine
            })
        async let started: Void = model.start()
        await Task.yield()
        #expect(await model.refreshInBackground())
        #expect(model.phase == .ready)
        await started
    }

    @Test func syncsBeforeItEnds() async {
        let bench = await SyncBench()
        let before = bench.engine.syncCalls.count
        #expect(await bench.model.refreshInBackground())
        #expect(bench.engine.syncCalls.dropFirst(before).contains(.syncNow))
    }
}
