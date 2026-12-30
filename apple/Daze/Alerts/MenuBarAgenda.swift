import DazeFFI
import Foundation

/// Remaining events for today and early events for tomorrow displayed in the menu bar panel.
nonisolated struct MenuBarAgenda: Equatable, Sendable {
    var today: [OccurrenceView] = []
    /// Number of remaining events today omitted by the row cap.
    var moreToday = 0
    var tomorrow: [OccurrenceView] = []

    static let mostAllDay = 3
    static let mostTimed = 6
    static let mostTomorrow = 3

    init(_ occurrences: [OccurrenceView], nowMs: Int64, in context: DateContext) {
        let day = context.day(atMs: nowMs)
        let left = occurrences.filter {
            $0.days(in: context).contains(day) && $0.endMs > nowMs
        }
        let (allDay, timed) = Self.split(left)
        today = Array(allDay.prefix(Self.mostAllDay)) + timed.prefix(Self.mostTimed)
        moreToday = left.count - today.count
        // Exclude multi-day events that already started today.
        let next = Self.split(
            occurrences.filter { $0.days(in: context).lowerBound == day + 1 })
        tomorrow = Array((next.allDay + next.timed).prefix(Self.mostTomorrow))
    }

    private static func split(
        _ occurrences: [OccurrenceView]
    ) -> (allDay: [OccurrenceView], timed: [OccurrenceView]) {
        (occurrences.filter { $0.allDay != nil }, occurrences.filter { $0.allDay == nil })
    }

    /// Compact time label: "9:00 AM", "Until 10:00 AM" if in progress, or "All day".
    static func time(
        of occurrence: OccurrenceView, nowMs: Int64, in context: DateContext
    ) -> String {
        if occurrence.allDay != nil { return String(localized: "All day") }
        guard occurrence.startMs <= nowMs, occurrence.endMs > nowMs else {
            return context.time(ms: occurrence.startMs)
        }
        let isToday = context.day(atMs: occurrence.endMs - 1) == context.day(atMs: nowMs)
        let end =
            isToday
            ? context.time(ms: occurrence.endMs)
            : context.format(
                context.day(atMs: occurrence.endMs), context.style.weekday(.abbreviated))
        return String(localized: "Until \(end)", comment: "An event in progress ends then.")
    }
}
