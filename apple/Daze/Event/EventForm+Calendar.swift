import DazeFFI
import Foundation

/// The event of a form as the calendar shows it while it is edited.
extension EventForm {
    var displayTitle: String {
        guard title.isEmpty else { return title }
        return isNew ? String(localized: "New event") : String(localized: "Untitled")
    }

    var calendar: CalendarView? { availableCalendars.first { $0.id == calendarID } }

    /// The color of the calendar it goes in, or the event's own.
    var hex: String { draft.color ?? calendar?.color ?? "" }

    /// Dates and times on the clock the event starts on.
    var clock: DateContext {
        startZone.flatMap(TimeZone.init(identifier:)).map(context.inZone) ?? context
    }

    /// The event ends on the day it starts, midnight included, so one date and two times say it all.
    var isWithinOneDay: Bool {
        !isAllDay && !hasTwoZones && end >= start && end <= WallTime(day: start.day + 1, minuteOfDay: 0)
    }

    /// Takes an end time that was typed without a date: the next time the clock shows it.
    func setEndMinute(_ minute: Int) {
        guard isWithinOneDay else {
            setEnd(WallTime(day: end.day, minuteOfDay: minute))
            return
        }
        let sameDay = WallTime(day: start.day, minuteOfDay: minute)
        setEnd(sameDay > start ? sameDay : sameDay + 1440)
    }

    /// Where a timed event of less than a day goes in a grid with `context`'s clock.
    func gridSpan(in context: DateContext) -> WallSpan? {
        guard !isAllDay else { return nil }
        let span = wallSpan(in: context)
        return span.minutes < 1440 ? span : nil
    }

    /// The days an all-day event, or one of a day or longer, covers as a bar.
    func barDays(in context: DateContext) -> ClosedRange<Day>? {
        if isAllDay { return firstDay...max(firstDay, lastDay) }
        let span = wallSpan(in: context)
        guard span.minutes >= 1440 else { return nil }
        return span.startDay...WallSpan.day(of: span.end - 1)
    }

    private func wallSpan(in context: DateContext) -> WallSpan {
        func minutes(_ time: WallTime, _ zone: String?) -> Int {
            // A floating time is the same on every clock.
            guard let zone, zone != context.calendar.timeZone.identifier,
                let timeZone = TimeZone(identifier: zone)
            else { return time.minutes }
            let date = context.inZone(timeZone).date(
                on: time.day, hour: time.minuteOfDay / 60, minute: time.minuteOfDay % 60)
            return context.wallMinutes(at: date)
        }
        let first = minutes(start, startZone)
        return WallSpan(start: first, end: max(first, minutes(end, endZone)))
    }
}
