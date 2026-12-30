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
            hasConference: false, hasNotes: false, canEdit: true)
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
}
