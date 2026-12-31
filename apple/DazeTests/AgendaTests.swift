import DazeFFI
import Foundation
import Testing

@testable import Daze

@MainActor
struct AgendaTests {
    let context = DateContext.test()
    let day = Day(year: 2027, month: 1, day: 13)

    private func timed(_ id: String, _ start: Int, on offset: Int = 0, hours: Int) -> OccurrenceView {
        let start = context.date(on: day + offset, hour: start).ms
        return occurrence(id, start, start + Int64(hours) * 3_600_000)
    }

    private func allDay(_ id: String, from offset: Int, days: Int) -> OccurrenceView {
        let (first, end) = (day + offset, day + offset + days)
        return occurrence(
            id, context.start(of: first).ms, context.start(of: end).ms,
            allDay: AllDayDates(start: first.localDate, end: end.localDate))
    }

    private func occurrence(
        _ id: String, _ start: Int64, _ end: Int64, allDay: AllDayDates? = nil
    ) -> OccurrenceView {
        OccurrenceView(
            id: id, eventId: id, seriesId: nil, key: "", calendarId: "c", title: id, location: nil,
            color: "#1A73E8", startMs: start, endMs: end, allDay: allDay, isRecurring: false,
            isOverride: false, status: .confirmed, isFree: false, rsvp: nil, hasGuests: false,
            hasConference: false, hasNotes: false, isBirthday: false, canEdit: true)
    }

    private func sections(
        _ occurrences: [OccurrenceView], always: Set<Day> = []
    ) -> [Day: [String]] {
        let agenda = Agenda(of: occurrences, on: day..<day + 5, always: always, in: context)
        #expect(agenda.sections.map(\.day) == agenda.sections.map(\.day).sorted())
        return Dictionary(
            uniqueKeysWithValues: agenda.sections.map {
                ($0.day, $0.rows.map { "\($0.occurrence.id): \($0.time.wording(in: context))" })
            })
    }

    @Test func anEventPastMidnightIsUnderBothDaysWithItsPartOfTheTime() {
        let party = timed("Party", 21, hours: 5)
        let breakfast = timed("Breakfast", 1, on: 1, hours: 1)
        let listed = sections([breakfast, party])
        #expect(listed[day] == ["Party: From 9:00\u{202F}PM"])
        // What carries over comes first, though the other event starts before it ends.
        #expect(listed[day + 1]?.first == "Party: Until 2:00\u{202F}AM")
        #expect(listed[day + 1]?.count == 2)
    }

    @Test func anEventThatEndsAtMidnightIsOnlyUnderItsDay() {
        #expect(sections([timed("Late show", 22, hours: 2)]).keys.sorted() == [day])
    }

    @Test func aLongEventIsUnderEveryDayOfTheRangeItTouches() {
        // Begins before the first day listed and ends after the last.
        #expect(sections([allDay("Trip", from: -2, days: 20)]).keys.sorted() == (0..<5).map { day + $0 })
        let train = sections([timed("Train", 20, hours: 30)])
        #expect(train[day + 1] == ["Train: All day"])
        #expect(train[day + 2] == ["Train: Until 2:00\u{202F}AM"])
        #expect(sections([allDay("Over", from: -3, days: 3)]).isEmpty)
    }

    @Test func allDayEventsComeFirst() {
        let listed = sections([timed("Early", 0, hours: 1), allDay("Holiday", from: 0, days: 1)])
        #expect(listed[day]?.map { $0.prefix(5) } == ["Holid", "Early"])
    }

    @Test func aDayWithoutEventsIsListedOnlyOnRequest() {
        let listed = sections([timed("A", 9, on: 2, hours: 1)], always: [day, day + 9])
        #expect(listed.keys.sorted() == [day, day + 2])
        #expect(listed[day] == [])
    }

    @Test func theCurrentTimeGoesAfterWhatHasStarted() throws {
        let agenda = Agenda(
            of: [
                allDay("Holiday", from: 0, days: 1), timed("Party", 21, on: -1, hours: 5),
                timed("Breakfast", 8, hours: 1), timed("Lunch", 12, hours: 1),
            ], on: day..<day + 1, in: context)
        let section = try #require(agenda.sections.first)
        func rows(_ hour: Int) -> Int { section.rowsBefore(nowMs: context.date(on: day, hour: hour).ms) }
        #expect(rows(6) == 2)
        #expect(rows(8) == 3)
        #expect(rows(23) == 4)
    }

    @Test func theLineUnderTodayIsWhatComesNextOrWhatIsOn() {
        let events = [
            allDay("Holiday", from: 0, days: 1), timed("Review", 10, hours: 1),
            timed("Lunch", 12, hours: 1),
        ]
        func status(_ minutes: Double, _ events: [OccurrenceView]) -> String {
            let rows = Agenda(of: events, on: day..<day + 1, in: context).sections.first?.rows ?? []
            return AgendaStatus(of: rows, nowMs: (context.start(of: day) + minutes * 60).ms)
                .wording(in: context).replacing("\u{202F}", with: " ")
        }
        #expect(status(8 * 60, events) == "Review at 10:00 AM")
        #expect(status(9 * 60 + 45, events) == "Review in 15 minutes")
        #expect(status(9 * 60 + 59.5, events) == "Review in 1 minute")
        #expect(status(10 * 60 + 5, events) == "Lunch at 12:00 PM")
        #expect(status(12 * 60 + 5, events) == "Lunch until 1:00 PM")
        #expect(status(14 * 60, events) == "Nothing else today")
        #expect(status(14 * 60, []) == "Nothing today")
    }
}
