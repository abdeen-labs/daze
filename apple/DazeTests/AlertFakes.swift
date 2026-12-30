import DazeFFI
import Foundation
import Synchronization

@testable import Daze

nonisolated let minute: Int64 = 60_000
nonisolated let hour: Int64 = 3_600_000

nonisolated extension AlertView {
    static func test(
        _ id: String, fireAt: Int64, start: Int64, end: Int64? = nil, event: String? = nil,
        title: String = "Standup", location: String? = nil, allDay: AllDayDates? = nil,
        conferenceUrl: String? = nil
    ) -> AlertView {
        AlertView(
            id: id, fireAtMs: fireAt, eventId: event ?? "event-\(id)", key: "key",
            calendarId: "work", calendarName: "Work", calendarColor: "#1A73E8", title: title,
            location: location, startMs: start, endMs: end ?? start + hour, allDay: allDay,
            conferenceUrl: conferenceUrl, isSnooze: false)
    }
}

/// Time that moves only when a test says so.
final class FakeClock: AlertClock {
    private(set) var now: Date
    private(set) var wakeAt: Date?
    private var action: (@MainActor () -> Void)?

    init(_ now: Date) { self.now = now }

    func wake(at date: Date, _ action: @escaping @MainActor () -> Void) {
        (wakeAt, self.action) = (date, action)
    }

    /// Sets the clock without its timer noticing, as while the Mac sleeps.
    func jump(to date: Date) { now = date }

    func fireIfDue() {
        guard let wakeAt, wakeAt <= now, let action else { return }
        (self.wakeAt, self.action) = (nil, nil)
        action()
    }
}

final class FakeAlertCenter: AlertCenter {
    struct Refused: Error {}

    var onResponse: ((AlertResponse, AlertTarget?) async -> Void)?
    var status = AlertPermission.allowed
    var refusals = 0
    private(set) var requests = 0
    private(set) var posted: [AlertNotice] = []
    private(set) var withdrawn: [String] = []
    var answerToRequest = AlertPermission.allowed

    /// How many plans were made: each one starts by reading the permission.
    private(set) var plans = 0

    func permission() async -> AlertPermission {
        plans += 1
        return status
    }

    func requestPermission() async throws {
        requests += 1
        status = answerToRequest
    }

    func post(_ notice: AlertNotice) async throws {
        await Task.yield()
        if refusals > 0 {
            refusals -= 1
            throw Refused()
        }
        posted.append(notice)
    }

    func displayed() async -> [AlertTarget] {
        posted.compactMap {
            guard case .event(let target, _) = $0.kind, !withdrawn.contains($0.id) else { return nil }
            return target
        }
    }

    func withdraw(_ ids: [String]) { withdrawn += ids }
}

/// A scheduler over a sample engine, or the real one, at 9:00 on Wednesday, January 13, 2038 in
/// New York. The real one uses the real clock and never lists an alert whose time had passed
/// when its event was added, so the date has to stay in the future.
@MainActor
final class AlertBench {
    let context = DateContext.test()
    let day = Day(year: 2038, month: 1, day: 13)
    let clock: FakeClock
    let center = FakeAlertCenter()
    let engine: any DazeEngineProtocol
    let scheduler: AlertScheduler

    init(mayAsk: Bool = false, engine: (any DazeEngineProtocol)? = nil, client: EngineClient? = nil) {
        let clock = FakeClock(context.date(on: day, hour: 9))
        let engine = engine ?? SampleEngine(empty: true, today: clock.now, context: context)
        var environment = AlertScheduler.Environment(center: center, clock: clock)
        environment.dates = { [context] in context }
        environment.mayAskPermission = mayAsk
        environment.coalescing = .milliseconds(20)
        let active = Box(false)
        environment.isAppActive = { active.value }
        self.active = active
        self.clock = clock
        self.engine = engine
        if case .none = try? engine.appSettings().defaultCalendarId {
            _ = try? engine.createLocalCalendar(name: "Home", color: "#33B679")
        }
        scheduler = AlertScheduler(
            engine: client ?? EngineClient { engine }, environment: environment)
    }

    final class Box { var value: Bool; init(_ value: Bool) { self.value = value } }
    let active: Box

    func at(_ hour: Int, _ minute: Int = 0, day offset: Int = 0) -> Date {
        context.date(on: day + offset, hour: hour, minute: minute)
    }

    /// Adds an event with alerts the given minutes before it, and returns its ID.
    @discardableResult
    func add(
        _ title: String, at start: Date, minutes: Int = 60, alerts: [UInt32] = [10],
        location: String? = nil, repeats: RepeatView = .none, floating: Bool = false
    ) throws -> String {
        var draft = try engine.draftForNewEvent(
            startMs: start.ms, endMs: start.ms + Int64(minutes) * 60_000, allDay: false)
        if floating, case .timed(let start, _, let end, _) = draft.time {
            draft.time = .timed(start: start, startZone: nil, end: end, endZone: nil)
        }
        draft.title = title
        draft.location = location
        draft.repeat = repeats
        draft.alerts = alerts.map { .before(minutes: $0) }
        return try engine.saveEvent(draft: draft, scope: .allEvents)
    }

    func occurrence(_ eventID: String) throws -> OccurrenceView {
        try engine.occurrences(startMs: at(0).ms, endMs: at(0, day: 60).ms)
            .first { $0.eventId == eventID }!
    }

    func start() async {
        scheduler.start()
        await scheduler.settle()
    }

    func change() async {
        scheduler.alertsMayHaveChanged()
        await scheduler.settle()
    }

    /// Lets time pass with the Mac awake: every timer on the way fires.
    func run(until date: Date) async {
        while let wake = clock.wakeAt, wake <= date {
            if wake > clock.now { clock.jump(to: wake) }
            clock.fireIfDue()
            await scheduler.settle()
        }
        clock.jump(to: date)
    }

    /// Lets time pass asleep, then wakes the Mac.
    func sleep(until date: Date) async {
        clock.jump(to: date)
        clock.fireIfDue()
        await change()
    }

    var titles: [String] { center.posted.map(\.title) }
}

/// Keeps the real engine's secrets in memory.
nonisolated final class MemorySecrets: SecretStore {
    private let values = Mutex<[String: Data]>([:])

    func get(key: String) throws -> Data? { values.withLock { $0[key] } }
    func set(key: String, value: Data) throws { values.withLock { $0[key] = value } }
    func delete(key: String) throws { values.withLock { $0[key] = nil } }
}

/// The real engine on a database of its own.
@MainActor
final class RealEngine {
    let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    let secrets = MemorySecrets()

    init() throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    }

    isolated deinit { try? FileManager.default.removeItem(at: folder) }

    /// Opens it, again after the first time, as a relaunch does.
    func open(
        syncHost: String? = nil, device: DeviceKind = .mac, secrets: (any SecretStore)? = nil
    ) throws -> DazeEngine {
        try DazeEngine.open(
            config: EngineConfig(
                databasePath: folder.appending(path: "test.sqlite").path(percentEncoded: false),
                deviceZone: "America/New_York",
                syncServer: syncHost.map { SyncServerConfig(host: $0, device: device) }),
            secrets: secrets ?? self.secrets)
    }
}
