import DazeFFI
import Foundation

/// Calendar preview helpers derived from the active editor form.
extension EventForm {
    var displayTitle: String {
        guard title.isEmpty else { return title }
        return isNew ? String(localized: "New event") : String(localized: "Untitled")
    }

    var calendar: CalendarView? { availableCalendars.first { $0.id == calendarID } }

    /// Effective hex color (event override or target calendar color).
    var hex: String { draft.color ?? calendar?.color ?? "" }

    /// Date context in the event's start time zone.
    var clock: DateContext {
        startZone.flatMap(TimeZone.init(identifier:)).map(context.inZone) ?? context
    }

    /// True when a single-zone timed event fits on one calendar day (including ending at midnight),
    /// allowing the inline time ribbon.
    var isWithinOneDay: Bool {
        !isAllDay && !hasTwoZones && end >= start && end <= WallTime(day: start.day + 1, minuteOfDay: 0)
    }

    /// Updates the end time from a time-only input, wrapping to the next day if earlier than or
    /// equal to start.
    func setEndMinute(_ minute: Int) {
        guard isWithinOneDay else {
            setEnd(WallTime(day: end.day, minuteOfDay: minute))
            return
        }
        let sameDay = WallTime(day: start.day, minuteOfDay: minute)
        setEnd(sameDay > start ? sameDay : sameDay + 1440)
    }

    /// Grid span in `context`'s time zone for timed events shorter than 24 hours; nil otherwise.
    func gridSpan(in context: DateContext) -> WallSpan? {
        guard !isAllDay else { return nil }
        let span = wallSpan(in: context)
        return span.minutes < 1440 ? span : nil
    }

    /// Day range for events rendered as all-day/multi-day bars (all-day or >= 24 hours).
    func barDays(in context: DateContext) -> ClosedRange<Day>? {
        if isAllDay { return firstDay...max(firstDay, lastDay) }
        let span = wallSpan(in: context)
        guard span.minutes >= 1440 else { return nil }
        return span.startDay...WallSpan.day(of: span.end - 1)
    }

    private func wallSpan(in context: DateContext) -> WallSpan {
        func minutes(_ time: WallTime, _ zone: String?) -> Int {
            // Floating times map directly without time-zone conversion.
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
