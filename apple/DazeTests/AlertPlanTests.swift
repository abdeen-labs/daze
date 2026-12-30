import DazeFFI
import Foundation
import Testing

@testable import Daze

@MainActor
struct AlertPlanTests {
    let now: Int64 = 1_800_000_000_000

    private func plan(
        _ pending: [AlertView], displayed: [AlertTarget] = [], starts: [String: Int64] = [:],
        canShow: Bool = true
    ) -> AlertPlan {
        AlertPlan(
            nowMs: now, horizonMs: now + 168 * hour, pending: pending, displayed: displayed,
            starts: starts, canShow: canShow)
    }

    @Test func waitsForTheNextAlert() {
        let plan = plan([
            .test("b", fireAt: now + 9 * minute, start: now + hour),
            .test("a", fireAt: now + 5 * minute, start: now + hour),
        ])
        #expect(plan.show.isEmpty)
        #expect(plan.next?.id == "a")
        #expect(plan.wakeMs == now + 5 * minute)
    }

    @Test func looksAgainAtTheHorizonWhenNothingIsPending() {
        #expect(plan([]).wakeMs == now + 168 * hour)
    }

    @Test func showsWhatIsDueAtThisInstant() {
        let plan = plan([.test("a", fireAt: now, start: now + 10 * minute)])
        #expect(plan.show.map(\.id) == ["a"])
        #expect(plan.next == nil)
    }

    @Test func showsOnlyTheNewestAlertOfAnEvent() {
        let plan = plan([
            .test("hour", fireAt: now - 50 * minute, start: now + 10 * minute, event: "e"),
            .test("ten", fireAt: now, start: now + 10 * minute, event: "e"),
        ])
        #expect(plan.show.map(\.id) == ["ten"])
        #expect(plan.skip.map(\.id) == ["hour"])
    }

    @Test func aFewOverdueAlertsShowOneByOne() {
        let plan = plan((1...4).map { .test("\($0)", fireAt: now - hour, start: now + Int64($0) * minute) })
        #expect(plan.show.count == 4)
        #expect(plan.summarize.isEmpty)
        // The most urgent is posted last, so it ends up on top.
        #expect(plan.show.last?.id == "1")
    }

    @Test func aFloodBecomesThreeAlertsAndASummary() {
        let allDay = AllDayDates(
            start: LocalDate(year: 2027, month: 1, day: 15),
            end: LocalDate(year: 2027, month: 1, day: 16))
        var pending = (1...6).map {
            AlertView.test("began-\($0)", fireAt: now - 2 * hour, start: now - Int64($0) * minute)
        }
        pending.append(.test("soon", fireAt: now - 2 * minute, start: now + 8 * minute))
        pending.append(.test("day", fireAt: now - 9 * hour, start: now - 9 * hour, allDay: allDay))
        pending.append(.test("due", fireAt: now, start: now + 10 * minute))
        let plan = plan(pending)
        #expect(plan.show.map(\.id) == ["began-2", "began-1", "soon", "due"])
        #expect(plan.summarize.map(\.id) == ["began-3", "began-4", "began-5", "began-6", "day"])
    }

    @Test func withdrawsWhatIsNoLongerTrue() {
        func shown(_ id: String) -> AlertTarget {
            AlertTarget(alertID: id, eventID: "e-\(id)", key: "k", startMs: now + hour)
        }
        let plan = plan(
            [.test("again", fireAt: now, start: now + 2 * hour)],
            displayed: [shown("same"), shown("moved"), shown("deleted"), shown("again")],
            starts: ["same": now + hour, "moved": now + 3 * hour, "again": now + 2 * hour])
        #expect(plan.withdraw == ["moved", "deleted"])
        #expect(plan.show.map(\.id) == ["again"])
    }

    @Test func leavesDueAlertsPendingWhileNotAllowed() {
        let plan = plan(
            [
                .test("due", fireAt: now, start: now + hour),
                .test("next", fireAt: now + minute, start: now + hour),
            ], canShow: false)
        #expect(plan.show.isEmpty && plan.summarize.isEmpty && plan.skip.isEmpty)
        // Waking for the overdue one would never end.
        #expect(plan.wakeMs == now + minute)
    }
}

@MainActor
struct AlertWordingTests {
    let context = DateContext.test()
    let today = Day(year: 2027, month: 1, day: 13)

    private func when(
        _ start: Date, from now: Date, context: DateContext? = nil
    ) -> String {
        AlertWording.when(
            .test("a", fireAt: now.ms, start: start.ms), nowMs: now.ms, in: context ?? self.context
        ).replacing("\u{202F}", with: " ")
    }

    private func at(_ hour: Int, _ minute: Int = 0, _ offset: Int = 0) -> Date {
        context.date(on: today + offset, hour: hour, minute: minute)
    }

    @Test func relativeTimes() {
        let now = at(9)
        #expect(when(at(9), from: now) == "Now, at 9:00 AM")
        #expect(when(at(9, 1), from: now) == "In 1 minute, at 9:01 AM")
        #expect(when(at(9, 10), from: now) == "In 10 minutes, at 9:10 AM")
        #expect(when(at(9, 10), from: now + 1.4) == "In 10 minutes, at 9:10 AM")
        #expect(when(at(10), from: now) == "In 1 hour, at 10:00 AM")
        #expect(when(at(11), from: now) == "In 2 hours, at 11:00 AM")
        #expect(when(at(10, 30), from: now) == "Today at 10:30 AM")
        #expect(when(at(9, 0, 1), from: now) == "Tomorrow at 9:00 AM")
        #expect(when(at(9, 0, 2), from: now) == "Friday at 9:00 AM")
        #expect(when(at(9, 0, 7), from: now) == "January 20 at 9:00 AM")
        #expect(when(at(8, 55), from: now) == "Started 5 minutes ago, at 8:55 AM")
        #expect(when(at(7), from: now) == "Started at 7:00 AM")
        #expect(when(at(21, 0, -1), from: now) == "Started yesterday at 9:00 PM")
        #expect(when(at(21, 0, -4), from: now) == "Started January 9 at 9:00 PM")
    }

    @Test func acrossMidnight() {
        #expect(when(at(0, 5, 1), from: at(23, 55)) == "In 10 minutes, at 12:05 AM")
        #expect(when(at(1, 0, 1), from: at(23)) == "Tomorrow at 1:00 AM")
        #expect(when(at(0, 30, 1), from: at(0, 20, 1)) == "In 10 minutes, at 12:30 AM")
        #expect(when(at(23, 50), from: at(0, 10, 1)) == "Started 20 minutes ago, at 11:50 PM")
    }

    @Test func followsTheLocale() {
        let german = DateContext.test("Europe/Berlin", locale: "de_DE")
        let start = german.date(on: today, hour: 14)
        #expect(when(start, from: start - 600, context: german).hasSuffix("14:00"))
    }

    @Test func allDayEvents() {
        func text(_ offset: Int) -> String {
            let day = today + offset
            return AlertWording.when(
                .test(
                    "a", fireAt: at(9).ms, start: context.start(of: day).ms,
                    allDay: AllDayDates(start: day.localDate, end: (day + 1).localDate)),
                nowMs: at(9).ms, in: context)
        }
        #expect(text(0) == "Today, all day")
        #expect(text(-1) == "Today, all day")
        #expect(text(1) == "Tomorrow, all day")
        #expect(text(3) == "Saturday, all day")
        #expect(text(10) == "January 23, all day")
    }

    @Test func aNoticeHasTheTitleTimeAndPlace() {
        let alert = AlertView.test(
            "a", fireAt: at(9).ms, start: at(9, 10).ms, title: "Dentist", location: "Pine Street")
        let notice = AlertNotice(alert, nowMs: at(9).ms, in: context)
        #expect(notice.title == "Dentist")
        #expect(notice.body.hasSuffix("\nPine Street"))
        #expect(notice.threadID == alert.eventId)
        #expect(notice.kind == .event(AlertTarget(alert), isUpcoming: true))
    }

    #if os(macOS)
        @Test func answersRoundTripThroughANotification() {
            let target = AlertTarget(alertID: "a", eventID: "e", key: "k", startMs: 1_800_000_000_000)
            #expect(AlertTarget(userInfo: target.userInfo) == target)
            #expect(AlertTarget(userInfo: [:]) == nil)
            for answer in [
                AlertResponse.open, .dismiss, .snooze(minutes: 5), .snooze(minutes: 60),
                .snoozeUntilStart,
            ] {
                #expect(AlertResponse(actionID: answer.actionID) == answer)
            }
            #expect(AlertResponse(actionID: "snooze-soon") == nil)
        }
    #endif
}
