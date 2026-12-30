import CoreGraphics
import DazeFFI
import Foundation

/// Places timed reminders in a day column. They have no length, so they take no width from the
/// events: a reminder lies over an event's body, or beside its title, and reminders at about
/// the same time stack downward.
nonisolated enum ReminderStacks {
    /// The part of a day's width that a reminder can take without covering an event's title,
    /// as fractions of the width.
    struct Gap: Equatable, Sendable {
        var start: CGFloat = 0
        var end: CGFloat = 1
        /// It lies over the body of an event, whose edge should stay in sight.
        var isOverEvent = false

        static let none = Gap(start: 0, end: 0, isOverEvent: true)
    }

    struct Placed: Equatable, Identifiable, Sendable {
        /// One reminder, or the ones that a "3 more" button stands for.
        var entries: [ReminderEntry]
        var isMore = false
        let day: Day
        /// From the top of the grid.
        var y: CGFloat
        let height: CGFloat
        var gap = Gap()

        var id: String { "\(isMore ? "more" : "chip")/\(day.number)/\(entries[0].id)" }

        init(_ entry: ReminderEntry, y: CGFloat, height: CGFloat) {
            entries = [entry]
            day = entry.day
            self.y = y
            self.height = height
        }
    }

    /// The part of an event block that has its title, from its top.
    static let titleBand: CGFloat = 2 * Theme.Event.textLine + Theme.Event.inset.height
    /// How many rows a reminder may be pushed below its time before it goes behind "more".
    private static let mostRows: CGFloat = 2

    /// `blocks` are the event blocks on screen, which stay where they are.
    static func place(
        _ entries: [ReminderEntry], over blocks: [OverlapLayout.Placed],
        in geometry: TimeGridGeometry, height: CGFloat = Theme.Reminder.gridChip
    ) -> [Placed] {
        let timed = entries.filter { $0.minute != nil && geometry.days.contains($0.day) }
        return Dictionary(grouping: timed, by: \.day).sorted { $0.key < $1.key }
            .flatMap { day, entries in
                let blocks = blocks.filter { $0.piece.day == day }.map {
                    (block: $0, frame: geometry.frame(of: $0))
                }
                return stack(entries, in: geometry, height: height).map { placed in
                    var placed = placed
                    placed.gap = gap(in: placed.y..<placed.y + height, among: blocks)
                    return placed
                }
            }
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
            // The first of a new stack always fits.
            if let last = placed.indices.last, end - y > mostRows * row {
                placed[last].entries.append(entry)
                placed[last].isMore = true
                continue
            }
            placed.append(Placed(entry, y: max(y, end), height: height))
            end = max(y, end) + row
        }
        // A stack late in the evening grows upward instead of past midnight.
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

    /// The widest part of the day without a title in `range`.
    private static func gap(
        in range: Range<CGFloat>, among blocks: [(block: OverlapLayout.Placed, frame: CGRect)]
    ) -> Gap {
        let touched = blocks.filter {
            range.overlaps($0.frame.minY..<max($0.frame.minY + 1, $0.frame.maxY))
        }.map { block, frame in
            let columns = CGFloat(block.columnCount)
            return (
                start: CGFloat(block.column) / columns,
                end: CGFloat(block.column + block.width) / columns,
                hasTitle: range.lowerBound < min(frame.maxY, frame.minY + titleBand)
            )
        }
        var gaps: [Gap] = []
        var end: CGFloat = 0
        for title in touched.filter(\.hasTitle).sorted(by: { $0.start < $1.start }) {
            if title.start > end { gaps.append(Gap(start: end, end: title.start)) }
            end = max(end, title.end)
        }
        if end < 1 { gaps.append(Gap(start: end, end: 1)) }
        guard var widest = gaps.max(by: { $0.end - $0.start < $1.end - $1.start }) else {
            return .none
        }
        widest.isOverEvent = touched.contains {
            $0.start < widest.end && $0.end > widest.start
        }
        return widest
    }
}

nonisolated extension TimeGridGeometry {
    func frame(of placed: ReminderStacks.Placed) -> CGRect {
        let index = days.lowerBound.distance(to: placed.day)
        let margin = Theme.Grid.gap / 2 + 4
        let left = edge(index) + margin
        let width = max(0, edge(index + 1) - margin - left)
        let gap = placed.gap
        // Without room for a few words beside the titles, it covers the end of them.
        guard (gap.end - gap.start) * width >= min(width, Theme.Reminder.leastWidth) else {
            return CGRect(
                x: left + 0.45 * width, y: placed.y, width: 0.55 * width, height: placed.height)
        }
        let indent = gap.isOverEvent ? min(Theme.Event.inset.width, width / 8) : 0
        return CGRect(
            x: left + gap.start * width + indent, y: placed.y,
            width: (gap.end - gap.start) * width - indent, height: placed.height)
    }

    /// The reminders under a finger, the ones drawn on top if there are several.
    func reminder(at location: CGPoint, among placed: [ReminderStacks.Placed])
        -> ReminderStacks.Placed?
    {
        let point = CGPoint(x: isRightToLeft ? width - location.x : location.x, y: location.y)
        return placed.last { frame(of: $0).contains(point) }
    }
}
