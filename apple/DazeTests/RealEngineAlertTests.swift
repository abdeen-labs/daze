import DazeFFI
import Foundation
import Testing

@testable import Daze

/// Alert scheduler integration tests against the real engine.
@MainActor
struct RealEngineAlertTests {
    @Test func alertsArePendingUntilDelivered() throws {
        let database = try RealEngine()
        let engine = try database.open()
        let bench = AlertBench(engine: engine)
        let start = bench.at(9)
        let now = start - 120
        try bench.add("Soon", at: start, minutes: 30, alerts: [1, 10])
        func pending(_ from: Date, _ to: Date, _ engine: DazeEngine) throws -> [AlertView] {
            try engine.pendingAlerts(fromMs: from.ms, toMs: to.ms, limit: 10)
        }
        // The 10-minute alert is overdue and included in pending alerts.
        let all = try pending(now, now + 600, engine)
        #expect(all.map { (start.ms - $0.fireAtMs) / minute } == [10, 1])
        // `toMs` is exclusive; `now + 1` returns only alerts already due.
        #expect(try pending(now, Date(ms: now.ms + 1), engine).map(\.id) == [all[0].id])
        #expect(try pending(start - 60, Date(ms: start.ms - minute + 1), engine).count == 2)
        #expect(try pending(start - 60, start - 60, engine).map(\.id) == [all[0].id])
        // Expired alerts are excluded once the event has ended.
        #expect(try pending(start + 1800, start + 3600, engine).isEmpty)

        #expect(try engine.markAlertDelivered(alertId: all[0].id))
        #expect(try !engine.markAlertDelivered(alertId: all[0].id))
        #expect(try pending(now, now + 600, engine).map(\.id) == [all[1].id])
        #expect(try pending(now, now + 600, database.open()).map(\.id) == [all[1].id])

        try engine.dismissAlert(alertId: all[1].id)
        #expect(try pending(now, now + 600, engine).isEmpty)
    }

    @Test func joinOpensTheCallOfAnEventThatHasOne() async throws {
        let database = try RealEngine()
        let bench = AlertBench(engine: try database.open())
        let link = "https://us02web.zoom.us/j/93123456789"
        try bench.add("Review", at: bench.at(9, 10), location: link)
        try bench.add("Dentist", at: bench.at(9, 10), location: "12 Main Street")
        await bench.start()
        var joined: [String] = []
        var opened: [AlertTarget?] = []
        bench.scheduler.onJoin = { joined.append($0.url) }
        bench.scheduler.onOpen = { opened.append($0) }
        let respond = try #require(bench.center.onResponse)
        let review = try #require(bench.center.posted.first { $0.title == "Review" })
        let dentist = try #require(bench.center.posted.first { $0.title == "Dentist" })
        #expect(review.hasCall && !dentist.hasCall)
        for notice in [review, dentist] {
            guard case .event(let target, _) = notice.kind else { return }
            await respond(.join, target)
        }
        #expect(joined == [link])
        // Events without a call fall back to opening the event.
        #expect(opened.compactMap(\.?.alertID) == [dentist.id])
    }

    @Test func aFullRoundOfAlerts() async throws {
        let database = try RealEngine()
        let bench = AlertBench(engine: try database.open())
        let id = try bench.add("Dentist", at: bench.at(10), minutes: 30, location: "Pine Street")
        await bench.start()
        await bench.run(until: bench.at(9, 50))
        #expect(bench.titles == ["Dentist"])

        // A snoozed alert still fires even after the event ends.
        let target = try #require(await bench.center.displayed().first)
        await bench.scheduler.respond(.snooze(minutes: 60), to: target)
        await bench.scheduler.settle()
        await bench.run(until: bench.at(10, 50))
        #expect(bench.titles == ["Dentist", "Dentist"])

        // Relaunching does not re-fire delivered alerts.
        let relaunched = AlertBench(engine: try database.open())
        relaunched.clock.jump(to: bench.at(10, 51))
        await relaunched.start()
        #expect(relaunched.center.posted.isEmpty)

        // Deleting the event withdraws its notification and causes subsequent snooze actions to fail.
        try bench.engine.deleteEvent(
            eventId: id, key: try bench.occurrence(id).key, scope: .allEvents, notifyGuests: false)
        await bench.change()
        #expect(await bench.center.displayed().isEmpty)
        await bench.scheduler.respond(.snooze(minutes: 5), to: target)
        #expect(bench.scheduler.lastError != nil)
    }

    @Test func anEventMovedAfterItsAlertAlertsAgain() async throws {
        let database = try RealEngine()
        let bench = AlertBench(engine: try database.open())
        let id = try bench.add("Dentist", at: bench.at(9, 10))
        await bench.start()
        #expect(bench.titles == ["Dentist"])
        try bench.engine.shiftOccurrence(
            eventId: id, key: try bench.occurrence(id).key, startDeltaMinutes: 120,
            endDeltaMinutes: 120, scope: .allEvents, notifyGuests: false)
        await bench.change()
        #expect(await bench.center.displayed().isEmpty)
        #expect(bench.clock.wakeAt == bench.at(11))
    }

    @Test func alertsAreNotPlannedUntilTheEngineHasTheNewTimeZone() async throws {
        let database = try RealEngine()
        let engine = try database.open()
        let client = EngineClient { engine }
        let bench = AlertBench(engine: engine, client: client)
        try bench.add("Floating", at: bench.at(12), floating: true)
        // Engine still has New York while the system clock has changed to Los Angeles.
        let model = AppModel(
            engine: client,
            clock: SystemClock(now: bench.at(9), context: .test("America/Los_Angeles")),
            defaults: UserDefaults(suiteName: "dev.abdeen.calendar.tests")!,
            alerts: bench.scheduler)
        await model.start()
        await bench.scheduler.settle()
        #expect(bench.clock.wakeAt == bench.at(11, 50))

        // Block the engine actor temporarily to delay applying the new time zone.
        let (started, isBusy) = AsyncStream.makeStream(of: Void.self)
        let release = DispatchSemaphore(value: 0)
        let work = Task {
            try await client.run { _ in
                isBusy.yield()
                release.wait()
            }
        }
        for await _ in started { break }
        let plans = bench.center.plans
        model.clock.onChange(true)
        try await Task.sleep(for: .milliseconds(200))
        #expect(bench.center.plans == plans)

        release.signal()
        try await work.value
        #expect(await model.wait { _ in bench.clock.wakeAt == bench.at(14, 50) })
    }

    @Test func aNewTimeZoneMovesFloatingAlerts() async throws {
        let database = try RealEngine()
        let bench = AlertBench(engine: try database.open())
        try bench.add("Floating", at: bench.at(12), floating: true)
        try bench.add("Fixed", at: bench.at(13))
        await bench.start()
        #expect(bench.clock.wakeAt == bench.at(11, 50))
        try bench.engine.setDeviceZone(zone: "America/Los_Angeles")
        await bench.change()
        #expect(bench.clock.wakeAt == bench.at(12, 50))
        await bench.run(until: bench.at(15))
        #expect(bench.titles == ["Fixed", "Floating"])
    }
}
