import CoreGraphics
import DazeFFI
import Foundation

/// Vertically stacks timed reminders within day columns. Overlapping reminders stack sequentially;
/// `GridContents` then lays them out horizontally alongside timed events.
nonisolated enum ReminderStacks {
    struct Placed: Equatable, Identifiable, Sendable {
        /// Single reminder entry, or grouped entries collapsed into an overflow chip.
        var entries: [ReminderEntry]
        var isMore = false
        let day: Day
        /// Vertical offset from the top of the time grid.
        var y: CGFloat
        let height: CGFloat
        /// Horizontal column placement matching `OverlapLayout.Placed` conventions.
        var column = 0
        var width = 1
        var columnCount = 1

        var id: String { "\(isMore ? "more" : "chip")/\(day.number)/\(entries[0].id)" }

        init(_ entry: ReminderEntry, y: CGFloat, height: CGFloat) {
            entries = [entry]
            day = entry.day
            self.y = y
            self.height = height
        }
    }

    /// Maximum row offset a stacked reminder can shift below its due time before collapsing into "more".
    private static let mostRows: CGFloat = 2

    /// Vertically stacks timed reminders for each day in `geometry` prior to horizontal overlap
    /// layout.
    static func place(
        _ entries: [ReminderEntry], in geometry: TimeGridGeometry, height: CGFloat
    ) -> [Placed] {
        let timed = entries.filter { $0.minute != nil && geometry.days.contains($0.day) }
        return Dictionary(grouping: timed, by: \.day).sorted { $0.key < $1.key }
            .flatMap { stack($0.value, in: geometry, height: height) }
    }

    private static func stack(
        _ entries: [ReminderEntry], in geometry: TimeGridGeometry, height: CGFloat
    ) -> [Placed] {
        let row = height + Theme.Reminder.stackGap
        let bottom = geometry.y(minute: WallSpan.minutesPerDay)
        var placed: [Placed] = []
        var end: CGFloat = 0
        for entry in entries.sorted(by: precedes) {
            let y = min(geometry.y(minute: entry.minute ?? 0), bottom - height)
            // Collapse into the previous chip once stacking would exceed `mostRows`.
            if let last = placed.indices.last, end - y > mostRows * row {
                placed[last].entries.append(entry)
                placed[last].isMore = true
                continue
            }
            placed.append(Placed(entry, y: max(y, end), height: height))
            end = max(y, end) + row
        }
        // Clamp late-evening stacks upward so they do not extend past midnight.
        var limit = bottom
        for index in placed.indices.reversed() where placed[index].y + height > limit {
            placed[index].y = max(0, limit - height)
            limit = placed[index].y - Theme.Reminder.stackGap
        }
        return placed
    }

    private static func precedes(_ a: ReminderEntry, _ b: ReminderEntry) -> Bool {
        let (first, second) = (a.minute ?? 0, b.minute ?? 0)
        return first != second ? first < second : a.reminder.id < b.reminder.id
    }
}

nonisolated extension TimeGridGeometry {
    func frame(of placed: ReminderStacks.Placed) -> CGRect {
        let across = span(
            on: placed.day, column: placed.column, width: placed.width,
            columnCount: placed.columnCount)
        return CGRect(x: across.x, y: placed.y, width: across.width, height: placed.height)
    }

    /// Converts a placed reminder chip into a `WallSpan.Piece` for horizontal overlap layout.
    func piece(of placed: ReminderStacks.Placed) -> WallSpan.Piece {
        // Small epsilon prevents floating-point rounding from inflating the minute span.
        let start = Int((placed.y / hourHeight * 60 + 0.01).rounded(.down))
        let end = Int(((placed.y + placed.height) / hourHeight * 60 - 0.01).rounded(.up))
        return WallSpan.Piece(
            occurrenceID: placed.id, day: placed.day, start: start,
            end: min(end, WallSpan.minutesPerDay), continuesBefore: false, continuesAfter: false)
    }

    /// Hit-tests placed reminders at `location`, preferring the topmost chip.
    func reminder(at location: CGPoint, among placed: [ReminderStacks.Placed])
        -> ReminderStacks.Placed?
    {
        let point = CGPoint(x: isRightToLeft ? width - location.x : location.x, y: location.y)
        return placed.last { frame(of: $0).contains(point) }
    }
}
