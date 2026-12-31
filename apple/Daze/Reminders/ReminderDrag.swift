import DazeFFI
import Foundation

/// Tracks a reminder drag across the all-day section and time grid,
/// adding or clearing a due time when crossing between them.
nonisolated struct ReminderDrag: Equatable, Sendable {
    enum Place: Equatable, Sendable {
        case day(Day)
        case time(GridPoint)
    }

    /// Current persisted due date of the reminder.
    let due: ReminderDueView
    var from: Place
    var to: Place

    var startedInAllDay: Bool { if case .day = from { true } else { false } }

    /// Proposed due date if dropped now, or nil if unchanged.
    var target: ReminderDueView? {
        let target: ReminderDueView
        switch (from, to) {
        case (.day(let start), .day(let day)):
            // An overdue reminder appears in today's all-day section while keeping its original due date.
            guard day != start else { return nil }
            target = ReminderDueView(day: day, minute: due.minute)
        case (.time, .day(let day)):
            target = ReminderDueView(day: day, minute: nil)
        case (.day, .time(let point)):
            target = ReminderDueView(day: point.day, minute: TimeDrag.snappedDown(point.minute))
        case (.time(let start), .time(let point)):
            let old = WallSpan.minutes(at: due.day, minute: due.minute ?? 0)
            let span = TimeDrag(
                kind: .move(WallSpan(start: old, end: old + TimeDrag.step)), from: start, to: point
            ).span
            target = ReminderDueView(
                day: span.startDay, minute: span.start - WallSpan.minutes(at: span.startDay, minute: 0))
        }
        return target == due ? nil : target
    }

    /// Visual preview position for the dragged reminder.
    var shown: (day: Day, minute: Int?) {
        switch to {
        // Always render in the all-day section while the pointer is over it, ignoring `target`'s time.
        case .day(let day): (day, nil)
        case .time: ((target ?? due).day, (target ?? due).minute)
        }
    }
}
