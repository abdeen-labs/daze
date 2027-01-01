import DazeFFI
import Foundation
import Synchronization
import Testing

@testable import Daze

@MainActor
struct AlertSchedulerTests {
    @Test func showsAnAlertAtItsTime() async throws {
        let bench = AlertBench()
        try bench.add("Dentist", at: bench.at(10), location: "Pine Street")
        await bench.start()
        #expect(bench.center.posted.isEmpty)
        #expect(bench.clock.wakeAt == bench.at(9, 50))
        #expect(bench.scheduler.next?.title == "Dentist")
        await bench.run(until: bench.at(9, 49))
        #expect(bench.center.posted.isEmpty)
        await bench.run(until: bench.at(9, 50))
        #expect(bench.titles == ["Dentist"])
        #expect(bench.scheduler.next == nil)
    }

    @Test func nothingShowsTwice() async throws {
        let bench = AlertBench()
        try bench.add("Dentist", at: bench.at(9, 10))
        await bench.start()
        for _ in 0..<3 { await bench.change() }
        await bench.run(until: bench.at(11))
        #expect(bench.titles == ["Dentist"])

        // A relaunch: new scheduler, same engine.
        let relaunched = AlertBench(engine: bench.engine)
        await relaunched.start()
        #expect(relaunched.center.posted.isEmpty)
    }

    @Test func racingSchedulersShareTheAlerts() async throws {
        let engine = SampleEngine(empty: true, today: AlertBench().clock.now, context: .test())
        let client = EngineClient { engine }
        let (a, b) = (
            AlertBench(engine: engine, client: client), AlertBench(engine: engine, client: client)
        )
        for index in 0..<3 { try a.add("Event \(index)", at: a.at(9, 10 - index)) }
        a.scheduler.start()
        b.scheduler.start()
        await a.scheduler.settle()
        await b.scheduler.settle()
        #expect((a.titles + b.titles).sorted() == ["Event 0", "Event 1", "Event 2"])
    }

    @Test func aDeletedEventNeverAlerts() async throws {
        let bench = AlertBench()
        let id = try bench.add("Dentist", at: bench.at(10))
        await bench.start()
        let occurrence = try bench.occurrence(id)
        try bench.engine.deleteEvent(eventId: id, key: occurrence.key, scope: .allEvents, notifyGuests: false)
        // Even when the change report is late, because the alert is claimed first.
        await bench.run(until: bench.at(10))
        #expect(bench.center.posted.isEmpty)
    }

    @Test func aMovedEventAlertsAtItsNewTime() async throws {
        let bench = AlertBench()
        let id = try bench.add("Dentist", at: bench.at(10))
        await bench.start()
        try bench.engine.shiftOccurrence(
            eventId: id, key: try bench.occurrence(id).key, startDeltaMinutes: 60,
            endDeltaMinutes: 60, scope: .allEvents, notifyGuests: false)
        await bench.change()
        #expect(bench.clock.wakeAt == bench.at(10, 50))
        await bench.run(until: bench.at(10, 49))
        #expect(bench.center.posted.isEmpty)
        await bench.run(until: bench.at(10, 50))
        #expect(bench.titles == ["Dentist"])
    }

    @Test func aShownAlertIsWithdrawnWithItsEvent() async throws {
        let bench = AlertBench()
        let id = try bench.add("Dentist", at: bench.at(9, 10))
        let other = try bench.add("Lunch", at: bench.at(9, 10))
        await bench.start()
        #expect(bench.center.posted.count == 2)
        try bench.engine.deleteEvent(
            eventId: id, key: try bench.occurrence(id).key, scope: .allEvents, notifyGuests: false)
        await bench.change()
        #expect(await bench.center.displayed().map(\.eventID) == [other])
    }

    // MARK: Sleep, clock and zone

    @Test func anAlertMissedInSleepShowsOnWaking() async throws {
        let bench = AlertBench()
        try bench.add("Dentist", at: bench.at(10))
        try bench.add("Over by then", at: bench.at(9, 15), minutes: 15)
        await bench.start()
        bench.clock.jump(to: bench.at(10, 5))
        // The timer hasn't fired; the wake notice alone has to do.
        await bench.change()
        #expect(bench.titles == ["Dentist"])
        #expect(bench.center.posted[0].body.hasPrefix("Started 5 minutes ago"))
    }

    @Test func aFloodIsSummarizedOnce() async throws {
        let bench = AlertBench()
        for index in 0..<12 {
            try bench.add("Event \(index)", at: bench.at(10, index), minutes: 180, alerts: [10, 30])
        }
        await bench.start()
        await bench.sleep(until: bench.at(11))
        #expect(bench.center.posted.count == 4)
        #expect(bench.center.posted[0].kind == .summary)
        #expect(bench.center.posted[0].title == "9 more alerts")
        #expect(bench.titles.last == "Event 11")
        await bench.change()
        await bench.run(until: bench.at(12))
        #expect(bench.center.posted.count == 4)
    }

    @Test func theClockCanJump() async throws {
        let bench = AlertBench()
        try bench.add("First", at: bench.at(10))
        try bench.add("Second", at: bench.at(12))
        await bench.start()
        bench.clock.jump(to: bench.at(9, 55))
        await bench.change()
        #expect(bench.titles == ["First"])
        // Back before the first alert: it doesn't repeat, and the second keeps its time.
        bench.clock.jump(to: bench.at(8))
        await bench.change()
        #expect(bench.clock.wakeAt == bench.at(11, 50))
        await bench.run(until: bench.at(11, 50))
        #expect(bench.titles == ["First", "Second"])
    }

    @Test(arguments: [false, true])
    func aWeeklyEventWithAMovedOccurrenceSurvivesDST(onTheRealEngine: Bool) async throws {
        // Clocks in New York go forward on March 14, 2027.
        let database = try RealEngine()
        let bench = AlertBench(engine: onTheRealEngine ? try database.open() : nil)
        let first = Day(year: 2027, month: 3, day: 4)
        func at(_ week: Int, _ hour: Int, _ minute: Int = 0) -> Date {
            bench.context.date(on: first + week * 7, hour: hour, minute: minute)
        }
        bench.clock.jump(to: at(0, 0))
        let id = try bench.add(
            "Review", at: at(0, 9),
            repeats: .rule(
                rule: RepeatRuleView(
                    frequency: .weekly, interval: 1, weekdays: [], monthly: .dayOfMonth,
                    end: .never)))
        let second = try #require(
            try bench.engine.occurrences(startMs: at(1, 0).ms, endMs: at(1, 23).ms).first)
        try bench.engine.shiftOccurrence(
            eventId: id, key: second.key, startDeltaMinutes: 120, endDeltaMinutes: 120,
            scope: .thisEvent, notifyGuests: false)
        var shownAt: [Date] = []
        await bench.start()
        while let wake = bench.clock.wakeAt, wake <= at(3, 0) {
            let count = bench.center.posted.count
            await bench.run(until: wake)
            if bench.center.posted.count > count { shownAt.append(wake) }
        }
        #expect(shownAt == [at(0, 8, 50), at(1, 10, 50), at(2, 8, 50)])
    }

    @Test func theRealTimerIsOnTimeAndKeepsOnlyTheLastRequest() async throws {
        let clock = WallClock()
        let due = Date.now + 0.3
        var fired: [(name: String, at: Date)] = []
        clock.wake(at: due - 0.2) { fired.append(("replaced", .now)) }
        clock.wake(at: due) { fired.append(("kept", .now)) }
        try await Task.sleep(for: .seconds(1.5))
        #expect(fired.map(\.name) == ["kept"])
        #expect(try #require(fired.first).at.timeIntervalSince(due) < 1)
        // A time already past, as after sleep or a clock change, fires at once.
        clock.wake(at: .now - 3600) { fired.append(("past", .now)) }
        try await Task.sleep(for: .milliseconds(500))
        #expect(fired.last?.name == "past")
    }

    // MARK: Many alerts and bursts

    @Test func moreAlertsThanTheSystemWouldHold() async throws {
        let bench = AlertBench()
        for index in 0..<150 { try bench.add("Event \(index)", at: bench.at(9, 11 + index)) }
        await bench.start()
        await bench.run(until: bench.at(13))
        #expect(bench.titles == (0..<150).map { "Event \($0)" })
    }

    @Test func overdueAlertsNeverHideLaterOnes() async throws {
        let bench = AlertBench()
        for index in 0..<230 {
            try bench.add("Old \(index)", at: bench.at(9, 5), minutes: 600)
        }
        try bench.add("Later", at: bench.at(15))
        await bench.start()
        #expect(bench.scheduler.next?.title == "Later")
        #expect(bench.clock.wakeAt == bench.at(14, 50))
    }

    @Test func aBurstOfChangesIsOnePlan() async throws {
        let bench = AlertBench()
        await bench.start()
        #expect(bench.center.plans == 1)
        for _ in 0..<100 { bench.scheduler.alertsMayHaveChanged() }
        await bench.scheduler.settle()
        #expect(bench.center.plans == 2)
    }

    // MARK: Answers

    @Test func snoozeAndDismiss() async throws {
        let bench = AlertBench()
        try bench.add("Dentist", at: bench.at(9, 10))
        await bench.start()
        let respond = try #require(bench.center.onResponse)
        var target = try #require(await bench.center.displayed().first)
        await respond(.snooze(minutes: 5), target)
        await bench.scheduler.settle()
        #expect(bench.clock.wakeAt == bench.at(9, 5))
        await bench.run(until: bench.at(9, 5))
        #expect(bench.center.posted.map { $0.body.prefix(12) } == ["In 10 minute", "In 5 minutes"])

        target = try #require(await bench.center.displayed().last)
        await respond(.snoozeUntilStart, target)
        await bench.scheduler.settle()
        await bench.run(until: bench.at(9, 10))
        #expect(bench.center.posted.last?.body.hasPrefix("Now") == true)

        target = try #require(await bench.center.displayed().last)
        await respond(.dismiss, target)
        await bench.scheduler.settle()
        await bench.run(until: bench.at(12))
        #expect(bench.center.posted.count == 3)
        #expect(bench.scheduler.lastError == nil)
    }

    @Test func answersWorkBeforeTheSchedulerStarts() async throws {
        let first = AlertBench()
        try first.add("Dentist", at: first.at(9, 10))
        await first.start()
        let target = try #require(await first.center.displayed().first)

        // The next launch exists only because of the answer. Nothing has called `start()`.
        let launched = AlertBench(engine: first.engine)
        var opened: [AlertTarget?] = []
        launched.scheduler.onOpen = { opened.append($0) }
        let respond = try #require(launched.center.onResponse)
        await respond(.open, target)
        #expect(opened == [target])
        await respond(.snooze(minutes: 5), target)
        await launched.start()
        await launched.run(until: launched.at(9, 5))
        #expect(launched.titles == ["Dentist"])
    }

    @Test func aFailedSnoozeIsReported() async throws {
        let bench = AlertBench()
        await bench.start()
        await bench.scheduler.respond(
            .snooze(minutes: 5),
            to: AlertTarget(alertID: "a", eventID: "gone", key: "2027-01-13", startMs: 0))
        await bench.scheduler.settle()
        #expect(bench.scheduler.lastError?.title == "Couldn’t update alert")
    }

    // MARK: Permission

    @Test func deniedAlertsWaitUntilAllowed() async throws {
        let bench = AlertBench()
        bench.center.status = .denied
        try bench.add("Dentist", at: bench.at(9, 10))
        await bench.start()
        #expect(bench.scheduler.permission == .denied)
        #expect(bench.center.posted.isEmpty)
        #expect(bench.scheduler.lastError == nil)
        bench.center.status = .quiet
        await bench.change()
        #expect(bench.titles == ["Dentist"])
    }

    @Test func asksOnceThereIsSomethingToAlertAbout() async throws {
        let bench = AlertBench(mayAsk: true)
        bench.center.status = .notAsked
        bench.active.value = true
        await bench.start()
        #expect(bench.center.requests == 0)
        try bench.add("Dentist", at: bench.at(10))
        await bench.change()
        for _ in 0..<50 where bench.scheduler.permission != .allowed {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(bench.center.requests == 1)
        #expect(bench.scheduler.permission == .allowed)
    }

    @Test func inTheBackgroundItAsksOnlyWhenAnAlertIsDue() async throws {
        let bench = AlertBench(mayAsk: true)
        bench.center.status = .notAsked
        bench.center.answerToRequest = .denied
        try bench.add("Dentist", at: bench.at(10))
        await bench.start()
        try await Task.sleep(for: .milliseconds(30))
        #expect(bench.center.requests == 0)
        await bench.run(until: bench.at(9, 50))
        try await Task.sleep(for: .milliseconds(60))
        await bench.change()
        #expect(bench.center.requests == 1)
        #expect(bench.scheduler.permission == .denied)
    }

    @Test func sampleDataNeverAsks() async throws {
        let bench = AlertBench(mayAsk: false)
        bench.center.status = .notAsked
        bench.active.value = true
        try bench.add("Dentist", at: bench.at(9, 10))
        await bench.start()
        try await Task.sleep(for: .milliseconds(30))
        #expect(bench.center.requests == 0)
    }

    // MARK: Failures

    @Test func aRefusedNotificationIsTriedAgain() async throws {
        let bench = AlertBench()
        bench.center.refusals = 1
        try bench.add("Dentist", at: bench.at(9, 10))
        await bench.start()
        #expect(bench.scheduler.lastError != nil)
        await bench.run(until: bench.at(9, 1))
        #expect(bench.titles == ["Dentist"])
        #expect(bench.scheduler.lastError == nil)
    }

    @Test func aFailingEngineIsTriedAgain() async throws {
        let failures = Mutex(2)
        let engine = SampleEngine(empty: true, today: AlertBench().clock.now, context: .test())
        let client = EngineClient {
            try failures.withLock {
                guard $0 > 0 else { return engine }
                $0 -= 1
                throw DazeError.Internal(message: "locked")
            }
        }
        let bench = AlertBench(engine: engine, client: client)
        try bench.add("Dentist", at: bench.at(9, 10))
        await bench.start()
        #expect(bench.scheduler.lastError?.title == "Couldn’t show alert")
        await bench.run(until: bench.at(9, 1))
        #expect(bench.titles == ["Dentist"])
        #expect(bench.scheduler.lastError == nil)
    }
}
