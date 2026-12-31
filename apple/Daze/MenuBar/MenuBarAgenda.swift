import DazeFFI
import Foundation

/// Remaining events for today and upcoming events for following days shown in the menu bar panel.
nonisolated struct MenuBarAgenda: Equatable, Sendable {
    /// Events starting on a day after today.
    struct LaterDay: Equatable, Sendable {
        let day: Day
        let events: [OccurrenceView]
        /// Number of that day's events omitted by the row cap.
        let more: Int
    }

    var today: [OccurrenceView] = []
    /// Number of remaining events today omitted by the row cap.
    var moreToday = 0
    /// Days after today that have events.
    var later: [LaterDay] = []

    static let mostAllDay = 3
    static let mostTimed = 6
    static let mostLater = 3
    static let mostReminders = 5

    /// `days` counts today.
    init(_ occurrences: [OccurrenceView], nowMs: Int64, days: Int, in context: DateContext) {
        let day = context.day(atMs: nowMs)
        let left = occurrences.filter {
            $0.days(in: context).contains(day) && $0.endMs > nowMs
        }
        let (allDay, timed) = Self.split(left)
        today = Array(allDay.prefix(Self.mostAllDay)) + timed.prefix(Self.mostTimed)
        moreToday = left.count - today.count
        // Multi-day events are listed only on the day they start.
        let byStart = Dictionary(grouping: occurrences) { $0.days(in: context).lowerBound }
        later = (1..<max(days, 1)).compactMap { offset in
            guard let starting = byStart[day + offset] else { return nil }
            let (allDay, timed) = Self.split(starting)
            let events = Array((allDay + timed).prefix(Self.mostLater))
            return LaterDay(day: day + offset, events: events, more: starting.count - events.count)
        }
    }

    #if os(macOS)
        /// Incomplete reminders that are overdue (oldest first) or due today.
        @MainActor static func reminders(in model: AppModel) -> [ReminderEntry] {
            guard model.menuBar.options.showsReminders else { return [] }
            return AgendaReminders.dated(on: model.clock.today, in: model)
                .filter { !$0.reminder.isCompleted }
        }
    #endif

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
        return String(
            localized: "Until \(end)",
            comment: "End time of an in-progress event, e.g. Until 10:00 AM")
    }
}
