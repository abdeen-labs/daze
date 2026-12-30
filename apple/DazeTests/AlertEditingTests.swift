import DazeFFI
import Foundation
import Testing

@testable import Daze

struct AlertRowsTests {
    private func row(_ rows: AlertRows, _ index: Int = 0) -> Int { rows.rows[index].id }

    @Test func showsTheLargestWholeUnit() {
        let rows = AlertRows(
            [0, 45, 90, 120, 1440, 20160].map { .before(minutes: $0) }, kind: .timed)
        #expect(
            rows.rows.map(\.form) == [
                .atStart, .before(.minutes), .before(.minutes), .before(.hours), .before(.days),
                .before(.weeks),
            ])
        #expect(rows.rows.dropFirst().map(\.amount) == [45, 90, 2, 1, 2])
    }

    @Test func typingSixtyMinutesStaysInMinutes() {
        var rows = AlertRows([.before(minutes: 10)], kind: .timed)
        rows.setAmount(60, of: row(rows))
        #expect(rows.rows[0].form == .before(.minutes))
        #expect(rows.rows[0].amount == 60)
        // The engine reporting the same alerts back doesn't change that.
        rows.sync(with: [.before(minutes: 60)])
        #expect(rows.rows[0].form == .before(.minutes))
    }

    @Test(arguments: [
        (TimeUnit.minutes, UInt32(40320)), (.hours, 40320), (.days, 40320), (.weeks, 40320),
    ])
    func amountsStopAtTwentyEightDays(unit: TimeUnit, limit: UInt32) {
        var rows = AlertRows([.before(minutes: 0)], kind: .timed)
        rows.setForm(.before(unit), of: row(rows))
        rows.setAmount(100_000, of: row(rows))
        #expect(rows.specs == [.before(minutes: limit)])
        rows.step(row(rows), by: 1)
        #expect(rows.specs == [.before(minutes: limit)])
        rows.setAmount(-3, of: row(rows))
        #expect(rows.specs == [.before(minutes: UInt32(unit.minutes))])
        rows.step(row(rows), by: -1)
        #expect(rows.specs == [.before(minutes: UInt32(unit.minutes))])
    }

    @Test func daysAndTimesStayInRange() {
        var rows = AlertRows([.onDay(daysBefore: 1, minuteOfDay: 540)], kind: .allDay)
        rows.setDaysBefore(90, of: row(rows))
        rows.setMinuteOfDay(5000, of: row(rows))
        #expect(rows.specs == [.onDay(daysBefore: 28, minuteOfDay: 1439)])
        rows.setDaysBefore(-1, of: row(rows))
        rows.setMinuteOfDay(-1, of: row(rows))
        #expect(rows.specs == [.onDay(daysBefore: 0, minuteOfDay: 0)])
    }

    @Test func changingTheUnitKeepsTheNumber() {
        var rows = AlertRows([.before(minutes: 10)], kind: .timed)
        rows.setForm(.before(.days), of: row(rows))
        #expect(rows.specs == [.before(minutes: 14400)])
        rows.setForm(.before(.weeks), of: row(rows))
        #expect(rows.specs == [.before(minutes: 40320)])
        rows.setForm(.atStart, of: row(rows))
        #expect(rows.specs == [.before(minutes: 0)])
        rows.setForm(.before(.minutes), of: row(rows))
        #expect(rows.specs == [.before(minutes: 10)])
    }

    @Test func theSameAlertCantBeThereTwice() {
        var rows = AlertRows(
            [.before(minutes: 60), .before(minutes: 10), .before(minutes: 60)], kind: .timed)
        #expect(rows.specs == [.before(minutes: 60), .before(minutes: 10)])
        rows.setAmount(60, of: row(rows, 1))
        #expect(rows.specs == [.before(minutes: 60), .before(minutes: 10)])
        #expect(rows.refused == .before(minutes: 60))
        // Another way of writing the same time is still the same alert.
        rows.setAmount(59, of: row(rows, 1))
        #expect(rows.refused == nil)
        rows.step(row(rows, 1), by: 1)
        #expect(rows.specs[1] == .before(minutes: 61))
        rows.setForm(.atStart, of: row(rows, 0))
        rows.setForm(.atStart, of: row(rows, 1))
        #expect(rows.specs == [.before(minutes: 0), .before(minutes: 61)])
        #expect(rows.refused == .before(minutes: 0))
    }

    @Test func typingLeavesUnusableNumbersForLater() {
        var rows = AlertRows([.before(minutes: 1), .before(minutes: 10)], kind: .timed)
        rows.setAmount(1, of: row(rows, 1), isTyping: true)
        #expect(rows.specs[1] == .before(minutes: 10))
        #expect(rows.refused == nil)
        rows.setAmount(15, of: row(rows, 1), isTyping: true)
        #expect(rows.specs[1] == .before(minutes: 15))
        rows.setAmount(99999, of: row(rows, 1), isTyping: true)
        #expect(rows.specs[1] == .before(minutes: 15))
    }

    @Test func addingNeverRepeatsAnAlert() {
        var timed = AlertRows([], kind: .timed)
        for _ in 0..<30 { timed.add(.relative) }
        #expect(timed.specs.count == 30)
        #expect(Set(timed.specs).count == 30)
        #expect(timed.specs[0] == .before(minutes: 10))

        var allDay = AlertRows([], kind: .allDay)
        allDay.add(.dayAndTime)
        #expect(allDay.specs == [.onDay(daysBefore: 1, minuteOfDay: 540)])
        // One at 9:00 for each day the engine allows, and then there are none left.
        for _ in 0..<40 { allDay.add(.dayAndTime) }
        #expect(Set(allDay.specs).count == 29)
        #expect(allDay.specs.count == 29)
    }

    @Test func anAllDayListKeepsARelativeAlert() {
        // Google counts all-day popups in minutes before midnight.
        let rows = AlertRows([.before(minutes: 1440)], kind: .allDay)
        #expect(rows.specs == [.before(minutes: 1440)])
        #expect(rows.rows[0].form == .before(.days))
    }

    /// The limits here and in the engine have to agree.
    @MainActor @Test func theEngineTakesTheLimitsAndNothingBeyond() throws {
        let temporary = try TemporaryEngine()
        let furthest = AlertDefaultsView(
            timed: [.before(minutes: UInt32(AlertRows.maxAmount(of: .minutes)))],
            allDay: [.onDay(daysBefore: UInt32(AlertRows.maxDays), minuteOfDay: 1439)])
        try temporary.engine.setAppAlertDefaults(defaults: furthest)
        var beyond = furthest
        beyond.timed = [.before(minutes: 40321)]
        #expect(throws: DazeError.self) {
            try temporary.engine.setAppAlertDefaults(defaults: beyond)
        }
        beyond = furthest
        beyond.allDay = [.onDay(daysBefore: 29, minuteOfDay: 0)]
        #expect(throws: DazeError.self) {
            try temporary.engine.setAppAlertDefaults(defaults: beyond)
        }
    }
}

struct AlertPhrasesTests {
    private let wording = AlertPhrases(locale: .us)

    @Test func describesEachAlert() {
        #expect(wording.alert(.before(minutes: 0)) == "at the start")
        #expect(wording.alert(.before(minutes: 90)) == "1 hour, 30 minutes before")
        #expect(wording.alert(.before(minutes: 20160)) == "2 weeks before")
        #expect(wording.alert(.onDay(daysBefore: 0, minuteOfDay: 540)).plainSpaces == "on the day at 9:00 AM")
        #expect(wording.alert(.onDay(daysBefore: 1, minuteOfDay: 540)).plainSpaces == "1 day before at 9:00 AM")
        #expect(wording.alert(.onDay(daysBefore: 3, minuteOfDay: 1050)).plainSpaces == "3 days before at 5:30 PM")
    }

    @Test func followsTheClockOfTheLocale() {
        let german = AlertPhrases(locale: Locale(identifier: "de_DE"))
        #expect(german.time(minuteOfDay: 1050) == "17:30")
        let twentyFour = AlertPhrases(locale: Locale(identifier: "en_US@hours=h23"))
        #expect(twentyFour.time(minuteOfDay: 1050) == "17:30")
        #expect(wording.time(minuteOfDay: 1440).plainSpaces == "12:00 AM")
    }

    @Test func joinsSeveral() {
        #expect(wording.alerts([.before(minutes: 10), .before(minutes: 5)]) == "10 minutes and 5 minutes before")
        #expect(wording.alerts([.before(minutes: 10), .before(minutes: 0)]) == "10 minutes before and at the start")
    }
}
