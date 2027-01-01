import DazeFFI
import Foundation
import Testing

@testable import Daze

@MainActor
struct EventFormTests {
    /// The last Tuesday of the month, and its fourth.
    static let tuesday = Day(year: 2027, month: 1, day: 26)

    static func draft(
        id: String? = nil, day: Day = tuesday, from: Int = 9 * 60, minutes: Int = 60,
        zone: String? = "America/New_York", endZone: String? = "America/New_York",
        repeats: RepeatView = .none, alerts: [AlertSpecView]? = nil
    ) -> EventDraft {
        let start = WallTime(day: day, minuteOfDay: from)
        return EventDraft(
            eventId: id, key: id == nil ? nil : day.key, calendarId: "home", title: "Lunch",
            notes: nil, location: nil, url: nil,
            time: .timed(
                start: start.localDateTime, startZone: zone, end: (start + minutes).localDateTime,
                endZone: endZone),
            repeat: repeats, alerts: alerts, availability: .busy, color: nil, visibility: nil)
    }

    static func allDayDraft(days: Int = 1, alerts: [AlertSpecView]? = nil) -> EventDraft {
        var draft = draft(alerts: alerts)
        draft.time = .allDay(start: tuesday.localDate, end: (tuesday + days).localDate)
        return draft
    }

    static func form(_ draft: EventDraft, isRecurring: Bool = false) -> EventForm {
        EventForm(
            draft: draft, isRecurring: isRecurring,
            calendars: [
                .sample(id: "home", source: .local, name: "Home", color: "#33B679"),
                .sample(id: "work", source: .local, name: "Work", color: "#1A73E8"),
                .sample(id: "feed", source: .link, name: "Feed", color: "#1A73E8"),
            ], context: .test())
    }

    // MARK: Time

    @Test func anEndTypedWithoutADateIsTheNextTimeItComes() {
        let form = Self.form(Self.draft(from: 22 * 60, minutes: 60))
        form.setEndMinute(23 * 60 + 30)
        #expect(form.end == WallTime(day: Self.tuesday, minuteOfDay: 23 * 60 + 30))
        form.setEndMinute(60)
        #expect(form.end == WallTime(day: Self.tuesday + 1, minuteOfDay: 60))
        // Once the end time rolls into the next day, subsequent time edits stay on that day.
        form.setEndMinute(120)
        #expect(form.end == WallTime(day: Self.tuesday + 1, minuteOfDay: 120))
    }

    @Test func theCalendarShowsTheFormOnItsOwnClock() {
        let form = Self.form(Self.draft(from: 23 * 60, zone: "America/Los_Angeles", endZone: "America/Los_Angeles"))
        // 11 PM in Los Angeles is 2 AM the next day in New York.
        let start = WallSpan.minutes(at: Self.tuesday + 1, minute: 120)
        #expect(form.gridSpan(in: .test()) == WallSpan(start: start, end: start + 60))
        #expect(form.barDays(in: .test()) == nil)
    }

    @Test func aDayOrLongerIsABar() {
        let long = Self.form(Self.draft(from: 0, minutes: 2 * 1440))
        #expect(long.gridSpan(in: .test()) == nil)
        #expect(long.barDays(in: .test()) == Self.tuesday...Self.tuesday + 1)
        let allDay = Self.form(Self.allDayDraft(days: 3))
        #expect(allDay.gridSpan(in: .test()) == nil)
        #expect(allDay.barDays(in: .test()) == Self.tuesday...Self.tuesday + 2)
    }

    @Test func movingTheStartKeepsTheLength() {
        let form = Self.form(Self.draft())
        form.setStart(WallTime(day: Self.tuesday + 3, minuteOfDay: 23 * 60 + 30))
        #expect(form.end == WallTime(day: Self.tuesday + 4, minuteOfDay: 30))
    }

    @Test func theLengthOnTheClockSurvivesDaylightSaving() {
        // Clocks go from 2:00 to 3:00 on March 14, 2027.
        let sunday = Day(year: 2027, month: 3, day: 14)
        let form = Self.form(Self.draft(day: sunday - 1, from: 60, minutes: 180))
        form.setStart(form.start + 1440)
        #expect(form.start == WallTime(day: sunday, minuteOfDay: 60))
        #expect(form.end == WallTime(day: sunday, minuteOfDay: 240))
        // A time the zone skips still goes to the engine as it was entered.
        form.setStart(WallTime(day: sunday, minuteOfDay: 150))
        guard case .timed(let start, _, _, _) = form.draft.time else {
            Issue.record("expected a timed event")
            return
        }
        #expect((start.hour, start.minute) == (2, 30))
    }

    @Test func anEndBeforeTheStartIsFlagged() {
        let form = Self.form(Self.draft())
        #expect(form.problem(in: .time) == nil)
        form.setEnd(form.start + -1)
        #expect(form.problem(in: .time) != nil)
        #expect(form.checkForSaving() == .time)
        form.setEnd(form.start)
        #expect(form.checkForSaving() == nil)

        form.setAllDay(true)
        form.setLastDay(form.firstDay - 1)
        #expect(form.checkForSaving() == .time)
    }

    @Test func aFlightCanLandBeforeItLeavesOnTheClock() {
        let form = Self.form(
            Self.draft(minutes: -120, zone: "Asia/Tokyo", endZone: "America/Los_Angeles"))
        #expect(form.hasTwoZones)
        #expect(form.checkForSaving() == nil)
        form.setStartZone("Asia/Seoul")
        #expect(form.endZone == "America/Los_Angeles")
    }

    @Test func oneZoneIsForBothEnds() {
        let form = Self.form(Self.draft())
        let start = form.start
        form.setStartZone("Asia/Tokyo")
        #expect(form.endZone == "Asia/Tokyo")
        #expect(form.start == start)
        form.setStartZone(nil)
        #expect(form.endZone == nil)
    }

    @Test func allDayAndBackRestoresTheTimes() {
        // 22:00 to midnight is one day; 22:00 to 1:00 is two.
        let toMidnight = Self.form(Self.draft(from: 22 * 60, minutes: 120))
        toMidnight.setAllDay(true)
        #expect(
            toMidnight.draft.time
                == .allDay(start: Self.tuesday.localDate, end: (Self.tuesday + 1).localDate))
        toMidnight.setAllDay(false)
        #expect(!toMidnight.isChanged)

        let late = Self.form(Self.draft(from: 22 * 60, minutes: 180))
        late.setAllDay(true)
        #expect(late.lastDay == Self.tuesday + 1)
        late.setFirstDay(Self.tuesday + 7)
        late.setAllDay(false)
        #expect(late.start == WallTime(day: Self.tuesday + 7, minuteOfDay: 22 * 60))
        #expect(late.end - late.start == 180)
    }

    @Test func anAllDayEventGetsATimeInTheDeviceZone() {
        let form = Self.form(Self.allDayDraft())
        #expect((form.firstDay, form.lastDay) == (Self.tuesday, Self.tuesday))
        form.defaultMinutes = 45
        form.setAllDay(false)
        #expect(form.draft.time == Self.draft(minutes: 45).time)
    }

    // MARK: Repeat

    @Test(arguments: RepeatPreset.allCases)
    func presetsRoundTrip(preset: RepeatPreset) {
        for end in [
            RepeatEndView.never, .count(occurrences: 5),
            .until(date: (Self.tuesday + 90).localDate),
        ] {
            let form = Self.form(Self.draft())
            form.repeatChoice = .preset(preset)
            form.repeatEnd = end
            #expect(form.draft.repeat == .rule(rule: preset.rule(end: end)))
            let reopened = Self.form(form.draft)
            #expect(reopened.repeatChoice == .preset(preset))
            #expect(reopened.repeatEnd == end)
            #expect(!reopened.isChanged)
        }
    }

    @Test func aRuleThatNamesTheStartsWeekdayIsThePreset() {
        var rule = RepeatPreset.weekly.rule()
        rule.weekdays = [.tuesday]
        #expect(RepeatPreset(matching: rule, start: Self.tuesday) == .weekly)
        #expect(RepeatPreset(matching: rule, start: Self.tuesday + 1) == nil)
        rule.weekdays = [.friday, .monday, .tuesday, .thursday, .wednesday]
        #expect(RepeatPreset(matching: rule, start: Self.tuesday) == .weekdays)
    }

    @Test func weekdaysFollowTheStart() {
        let form = Self.form(Self.draft())
        form.repeatChoice = .preset(.weekly)
        form.repeatChoice = .custom
        form.interval = 2
        #expect(form.repeats(on: .tuesday))
        form.setStart(form.start + 1440)
        #expect(form.repeats(on: .wednesday) && !form.repeats(on: .tuesday))
        form.setRepeats(true, on: .monday)
        #expect(form.rule?.weekdays == [.monday, .wednesday])
        form.setRepeats(false, on: .monday)
        form.setRepeats(false, on: .wednesday)
        #expect(form.repeats(on: .wednesday), "the last weekday stays")
    }

    @Test func customStartsFromThePreset() {
        let form = Self.form(Self.draft())
        form.repeatChoice = .preset(.monthlyOnWeekday)
        form.repeatChoice = .custom
        #expect(form.frequency == .monthly)
        #expect(form.monthlyMode == .weekdayOfMonth)
        #expect(form.rule == RepeatPreset.monthlyOnWeekday.rule())
    }

    @Test func aRuleTheFormCannotShowIsLeftAlone() {
        let kept = RepeatView.custom(
            ruleText: "RRULE:FREQ=MONTHLY;BYDAY=TU;BYSETPOS=2",
            summary: "Every month on the second Tuesday")
        let form = Self.form(Self.draft(id: "a", repeats: kept), isRecurring: true)
        #expect(form.repeatChoice == .keep)
        form.title = "Dinner"
        form.setStart(form.start + 60)
        #expect(form.draft.repeat == kept)
        #expect(form.scopes.contains(.thisEvent))
        form.repeatChoice = .custom
        #expect(form.draft.repeat == .rule(rule: RepeatPreset.weekly.rule()))
        #expect(!form.scopes.contains(.thisEvent))
        form.repeatChoice = .keep
        #expect(form.draft.repeat == kept)
    }

    @Test func aLastDateBeforeTheStartIsFlagged() {
        let form = Self.form(Self.draft())
        form.repeatChoice = .preset(.daily)
        form.repeatEnd = .until(date: (Self.tuesday - 1).localDate)
        #expect(form.checkForSaving() == .repeats)
        form.setStart(form.start + -1440)
        #expect(form.checkForSaving() == nil)
    }

    // MARK: Scopes

    @Test func movingARepeatingEventDoesNotChangeItsRule() {
        var rule = RepeatPreset.weekly.rule()
        rule.weekdays = [.tuesday]
        let draft = Self.draft(id: "a", repeats: .rule(rule: rule))
        let form = Self.form(draft, isRecurring: true)
        form.setStart(form.start + 1440)
        #expect(form.draft.repeat == draft.repeat, "the engine moves the rule, not the form")
        #expect(form.scopes == [.thisEvent, .thisAndFollowing, .allEvents])
    }

    @Test func aRuleOrCalendarChangeIsNotForOneEvent() {
        let draft = Self.draft(id: "a", repeats: .rule(rule: RepeatPreset.weekly.rule()))
        let changes: [(EventForm) -> Void] = [
            { $0.repeatChoice = .never }, { $0.repeatChoice = .preset(.daily) },
            { $0.repeatEnd = .count(occurrences: 3) }, { $0.calendarID = "work" },
        ]
        for change in changes {
            let form = Self.form(draft, isRecurring: true)
            change(form)
            #expect(form.scopes == [.thisAndFollowing, .allEvents])
        }
        let same = Self.form(draft, isRecurring: true)
        same.repeatChoice = .custom
        #expect(same.scopes.contains(.thisEvent), "custom with the same rule changes nothing")
        #expect(!same.isChanged)
    }

    // MARK: Alerts

    @Test func alertsConvertAndSaySo() {
        let form = Self.form(
            Self.draft(alerts: [.before(minutes: 10), .before(minutes: 60), .before(minutes: 2880)]))
        form.setAllDay(true)
        #expect(
            form.draft.alerts
                == [.onDay(daysBefore: 0, minuteOfDay: 540), .onDay(daysBefore: 2, minuteOfDay: 540)])
        #expect(form.alertsWereConverted)
        form.setAllDay(false)
        #expect(!form.isChanged, "undoing the switch brings the old alerts back")
        #expect(!form.alertsWereConverted)

        let allDay = Self.form(Self.allDayDraft(alerts: [.onDay(daysBefore: 1, minuteOfDay: 1020)]))
        allDay.setAllDay(false)
        #expect(allDay.draft.alerts == [.before(minutes: 1440)])
    }

    @Test func defaultAlertsNeedNoConversion() {
        let form = Self.form(Self.draft())
        form.setAllDay(true)
        #expect(form.draft.alerts == nil)
        #expect(!form.alertsWereConverted)
        form.setAlertChoice(.custom)
        #expect(form.draft.alerts == [.onDay(daysBefore: 1, minuteOfDay: 540)])
    }

    @Test func removingTheLastAlertMeansNone() throws {
        let form = Self.form(Self.draft(alerts: [.before(minutes: 5)]))
        form.addAlert()
        #expect(form.draft.alerts == [.before(minutes: 5), .before(minutes: 10)])
        form.alertRows.map(\.id).forEach(form.removeAlert)
        #expect(form.alertChoice == .none)
        #expect(form.draft.alerts == [])
        form.addAlert()
        #expect(
            form.draft.alerts == [.before(minutes: 10)],
            "Expected addAlert() to append a default 10-minute alert after clearing all alerts")
        form.setAlertChoice(.standard)
        #expect(form.draft.alerts == nil)
    }

    @Test func alertsCanGoBackToHowTheyWere() {
        let form = Self.form(Self.draft(alerts: [.before(minutes: 5)]))
        form.setAllDay(true)
        let draft = form.draft
        let saved = form.alertState
        form.addAlert()
        form.alertRows.map(\.id).forEach(form.removeAlert)
        #expect(form.draft != draft)
        form.alertState = saved
        #expect(form.draft == draft)
        form.setAllDay(false)
        #expect(
            !form.isChanged,
            "Expected toggling all-day back off to restore the original timed alerts without marking the form changed"
        )
    }

    // MARK: Changes and calendars

    @Test func onlyRealChangesCount() {
        var draft = Self.draft()
        draft.notes = ""
        let form = Self.form(draft)
        #expect(!form.isChanged)
        form.title = "Dinner"
        #expect(form.isChanged)
        form.title = "Lunch"
        form.location = "Here"
        form.location = ""
        #expect(!form.isChanged)
        form.setStart(form.start + 15)
        form.setStart(form.start + -15)
        #expect(!form.isChanged)
    }

    @Test func onlyCalendarsThatTakeEventsAreOffered() {
        let form = Self.form(Self.draft())
        #expect(form.availableCalendars.map(\.id) == ["home", "work"])
        #expect(!form.isReadOnly)
        var draft = Self.draft(id: "a")
        draft.calendarId = "feed"
        #expect(Self.form(draft).isReadOnly)
    }

    @Test func aCalendarWithoutAvailabilityOrColorsLosesThem() {
        var plain = CalendarView.sample(id: "plain", source: .local, name: "Plain", color: "#000000")
        plain.capabilities.availability = false
        plain.capabilities.eventColors = false
        var draft = Self.draft()
        draft.color = "#D50000"
        let form = EventForm(
            draft: draft, isRecurring: false,
            calendars: [.sample(id: "home", source: .local, name: "Home", color: "#33B679"), plain],
            context: .test())
        form.availability = .free
        form.calendarID = "plain"
        #expect(!form.showsAvailability)
        #expect(form.draft.availability == .busy)
        #expect(form.draft.color == nil)
        form.calendarID = "home"
        #expect(form.draft.availability == .free)
        #expect(form.draft.color == "#D50000")
    }

    // MARK: Problems

    @Test func linksAreCompletedOrFlagged() {
        let form = Self.form(Self.draft())
        form.url = "example.com/menu"
        #expect(form.checkForSaving() == nil)
        #expect(form.draft.url == "https://example.com/menu")
        form.url = "javascript:alert(1)"
        #expect(form.checkForSaving() == .url)
        #expect(form.problem(in: .url) != nil)
    }

    @Test func aFailedSaveShowsUntilTheFormChanges() {
        let form = Self.form(Self.draft())
        form.beginSaving()
        #expect(form.isSaving)
        form.saveFailed(DazeError.NotFound(message: ""), scope: .allEvents)
        #expect(!form.isSaving)
        #expect(form.problem(in: .form) != nil)
        form.title = "Dinner"
        #expect(form.problem(in: .form) == nil)
    }
}
