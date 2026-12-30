import DazeFFI
import Foundation

@testable import Daze

/// The app in an account with this Mac, an iPhone, another Mac and a device that is new.
@MainActor
struct SyncBench {
    let engine: SampleEngine
    let center = FakeAlertCenter()
    let pushCenter = FakePushCenter()
    let pushes: PushedAlerts
    let now: Date
    let model: AppModel
    var sync: SyncModel { model.sync }

    init(_ setUp: (inout SampleSync) -> Void = { _ in }) async {
        let context = DateContext.test()
        let now = context.date(on: Day(year: 2027, month: 1, day: 13), hour: 9)
        self.now = now
        engine = SampleEngine(today: now, context: context, withSync: true)
        engine.updateSync(setUp)
        let defaults = UserDefaults(suiteName: "dev.abdeen.calendar.tests.sync")!
        defaults.removePersistentDomain(forName: "dev.abdeen.calendar.tests.sync")
        let client = EngineClient { [engine] in engine }
        var environment = AlertScheduler.Environment(
            center: center, clock: FakeClock(now))
        environment.mayAskPermission = false
        let sync = SyncModel(suggestedName: "Test Mac")
        pushes = PushedAlerts(
            engine: client, sync: sync, center: pushCenter, environment: .development,
            now: { now })
        model = AppModel(
            engine: client, clock: SystemClock(now: now, context: context), defaults: defaults,
            alerts: AlertScheduler(engine: client, environment: environment),
            sync: sync, pushes: pushes)
        await model.start()
    }

    /// Without an account, as after the first launch.
    static func withoutAccount(checks: [SampleSync.Check] = []) async -> SyncBench {
        await SyncBench {
            $0.getOut()
            $0.checks = checks
        }
    }

    /// What was asked of the engine while `work` ran, without the syncs.
    func calls(during work: () async throws -> Void) async rethrows -> [SampleSync.Call] {
        let before = engine.syncCalls.count
        try await work()
        return engine.syncCalls.dropFirst(before).filter { $0 != .syncNow }
    }

    func wait(until condition: () -> Bool) async -> Bool {
        await model.wait { _ in condition() }
    }
}

final class FakePushCenter: PushCenter {
    var status = AlertPermission.notAsked
    private(set) var requests = 0
    private(set) var withdrawn: [String] = []

    func permission() async -> AlertPermission { status }
    func requestPermission() async throws {
        requests += 1
        status = .allowed
    }
    func withdraw(_ ids: [String]) { withdrawn += ids }
}

extension RecoveryKeyModel {
    /// Types the groups that are asked for, as the person reads them from their paper.
    func answer(from groups: [String]) {
        (first, second) = (groups[positions[0] - 1], groups[positions[1] - 1])
    }
}
