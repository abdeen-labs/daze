import DazeFFI
import Foundation

/// A drag of a reminder in the day and week views. It can go from the all-day section to the
/// time grid and back, which gives it a time or takes it away.
nonisolated struct ReminderDrag: Equatable, Sendable {
    enum Place: Equatable, Sendable {
        case day(Day)
        case time(GridPoint)
    }

    /// The due date it has.
    let due: ReminderDueView
    var from: Place
    var to: Place

    var startedInAllDay: Bool { if case .day = from { true } else { false } }

    /// The due date it would get if the drag ended now. Nil when it stays as it is.
    var target: ReminderDueView? {
        let target: ReminderDueView
        switch (from, to) {
        case (.day(let start), .day(let day)):
            // An overdue reminder is in today's section, but its date is an earlier one.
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

    /// Where to draw it now.
    var shown: (day: Day, minute: Int?) {
        switch to {
        // Not `target`'s time: this is where the pointer is, and it's the all-day section.
        case .day(let day): (day, nil)
        case .time: ((target ?? due).day, (target ?? due).minute)
        }
    }
}
