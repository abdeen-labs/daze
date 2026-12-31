import DazeFFI
import Foundation
import Testing

@testable import Daze

struct EventWordingTests {
    let context = DateContext.test()
    let today = Day(year: 2027, month: 1, day: 13)

    /// Formatters use narrow and thin spaces that differ between systems.
    private func plain(_ text: String?) -> String? {
        text?.replacing("\u{202F}", with: " ").replacing("\u{2009}", with: " ")
    }

    // MARK: Repeat

    @Test func presetsArePhrasedFromTheStart() {
        func labels(_ day: Day) -> [String] {
            RepeatPreset.allCases.map { $0.rule().summary(start: day, in: context) }
        }
        #expect(
            labels(Day(year: 2027, month: 6, day: 29)) == [
                "Every day", "Every weekday", "Every week on Tuesday", "Every month on the 29th",
                "Every month on the last Tuesday", "Every year on June 29",
            ])
        #expect(labels(Day(year: 2027, month: 1, day: 1))[4] == "Every month on the first Friday")
        #expect(labels(Day(year: 2027, month: 1, day: 22))[4] == "Every month on the fourth Friday")
        // The fourth and last Tuesday of its month: the engine writes that as the last.
        #expect(labels(Day(year: 2027, month: 1, day: 26))[4] == "Every month on the last Tuesday")
    }

    @Test func rulesBecomeSentences() {
        let tuesday = Day(year: 2027, month: 1, day: 26)
        func rule(
            _ frequency: FrequencyView, _ interval: UInt32, _ weekdays: [WeekdayView] = [],
            _ monthly: MonthlyModeView = .dayOfMonth, end: RepeatEndView = .never
        ) -> String {
            RepeatRuleView(
                frequency: frequency, interval: interval, weekdays: weekdays, monthly: monthly,
                end: end
            ).summary(start: tuesday, in: context)
        }
        #expect(rule(.daily, 3) == "Every 3 days")
        #expect(rule(.weekly, 1) == "Every week on Tuesday")
        #expect(
            rule(.weekly, 2, [.thursday, .tuesday], end: .count(occurrences: 12))
                == "Every 2 weeks on Tuesday and Thursday, 12 times")
        #expect(
            rule(.weekly, 1, [.monday, .tuesday, .wednesday, .thursday, .friday]) == "Every weekday")
        #expect(
            rule(.monthly, 1, [], .weekdayOfMonth, end: .until(date: (tuesday + 36).localDate))
                == "Every month on the last Tuesday until March 3, 2027")
        #expect(rule(.monthly, 2) == "Every 2 months on the 26th")
        #expect(rule(.yearly, 1) == "Every year on January 26")
    }

    // MARK: Alerts

    @Test func alertsInWords() {
        func words(_ spec: AlertSpecView, allDay: Bool = false) -> String? {
            plain(spec.description(isAllDay: allDay, in: context))
        }
        #expect(words(.before(minutes: 0)) == "At the start")
        #expect(words(.before(minutes: 90)) == "1 hour, 30 minutes before")
        #expect(words(.before(minutes: 10080)) == "1 week before")
        #expect(words(.before(minutes: 14400)) == "10 days before")
        #expect(words(.onDay(daysBefore: 0, minuteOfDay: 540), allDay: true) == "On the day at 9:00 AM")
        #expect(words(.onDay(daysBefore: 1, minuteOfDay: 1020), allDay: true) == "1 day before at 5:00 PM")
        // Fifteen hours before midnight.
        #expect(words(.before(minutes: 900), allDay: true) == "1 day before at 9:00 AM")
    }

    // MARK: Time

    private func wording(
        _ start: Date, minutes: Int, allDay: AllDayDates? = nil, time: EventTimeView? = nil
    ) -> EventTimeWording {
        let occurrence = OccurrenceView(
            id: "x", eventId: "x", seriesId: nil, key: "k", calendarId: "c", title: "",
            location: nil, color: "#1A73E8", startMs: start.ms,
            endMs: start.ms + Int64(minutes) * 60_000, allDay: allDay, isRecurring: false,
            isOverride: false, status: .confirmed, isFree: false, rsvp: nil, hasGuests: false,
            hasConference: false, hasNotes: false, isBirthday: false, canEdit: true)
        return EventTimeWording(occurrence, time: time, today: today, in: context)
    }

    @Test func timedEvents() {
        let sameDay = wording(context.date(on: today, hour: 10), minutes: 90)
        #expect(sameDay.date == "Wednesday, January 13")
        #expect(plain(sameDay.time) == "10:00 – 11:30 AM")
        #expect(sameDay.elsewhere == nil)

        let toMidnight = wording(context.date(on: today, hour: 22), minutes: 120)
        #expect(toMidnight.date == "Wednesday, January 13")
        #expect(plain(toMidnight.time) == "10:00 PM – 12:00 AM")

        let overnight = wording(context.date(on: today, hour: 21), minutes: 26 * 60)
        #expect(plain(overnight.date) == "Wed, Jan 13 at 9:00 PM – Thu, Jan 14 at 11:00 PM")
        #expect(overnight.time == nil)

        let nextYear = wording(context.date(on: today + 365, hour: 10), minutes: 60)
        #expect(nextYear.date == "Thursday, January 13, 2028")
    }

    @Test func allDayEvents() {
        func allDay(_ days: Int) -> EventTimeWording {
            wording(
                context.start(of: today), minutes: days * 1440,
                allDay: AllDayDates(start: today.localDate, end: (today + days).localDate))
        }
        #expect(allDay(1).date == "Wednesday, January 13")
        #expect(allDay(1).time == "All day")
        #expect(allDay(3).date == "Wed, Jan 13 – Fri, Jan 15")
        #expect(allDay(3).time == "All day, 3 days")
    }

    @Test func theEventsOwnZone() {
        func elsewhere(hour: Int, minutes: Int = 60, _ zone: String?, _ endZone: String? = nil) -> String? {
            let start = context.date(on: today, hour: hour)
            // Only the zones matter here; the instants come from the occurrence.
            let time = EventTimeView.timed(
                start: WallTime(day: today, minuteOfDay: 0).localDateTime, startZone: zone,
                end: WallTime(day: today, minuteOfDay: 0).localDateTime, endZone: endZone ?? zone)
            return plain(wording(start, minutes: minutes, time: time).elsewhere)
        }
        #expect(elsewhere(hour: 9, nil) == nil)
        #expect(elsewhere(hour: 9, "America/New_York") == nil)
        #expect(elsewhere(hour: 9, "America/Toronto") == nil, "another name for the same time")
        #expect(elsewhere(hour: 9, "Europe/Paris") == "3:00 – 4:00 PM in Paris")
        #expect(
            elsewhere(hour: 20, "Asia/Tokyo")
                == "Thu, Jan 14 at 10:00 AM – 11:00 AM in Tokyo")
        #expect(
            elsewhere(hour: 9, minutes: 360, "America/New_York", "America/Los_Angeles")
                == "9:00 AM in New York – 12:00 PM in Los Angeles")
    }

    @Test func zonesAreFoundByCityNameAndOffset() throws {
        let choice = try #require(
            ZoneChoice(
                "America/New_York", at: context.date(on: today, hour: 9),
                locale: Locale(identifier: "en_US")))
        #expect(choice.city == "New York")
        #expect(["new york", "eastern", "america", "GMT-5", "york east"].allSatisfy(choice.matches))
        #expect(!choice.matches("paris"))
    }
}
