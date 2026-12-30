import Foundation

/// The month view scrolls week by week without end. This decides what shows for a position,
/// which is the first day of the top row.
nonisolated enum MonthScroll {
    /// Rows on screen, enough for every month to fit when its first week is at the top.
    static let rows = 6
    private static let days = 7 * rows

    /// The top row when the month of `day` opens.
    static func top(for day: Day, in context: DateContext) -> Day {
        context.startOfWeek(containing: day.firstOfMonth)
    }

    static func visibleDays(from top: Day) -> Range<Day> { top..<top + days }

    /// The first day of the month the view is about: the one in the middle of the third row.
    /// An opened month always has that day, and a month takes over as it fills most rows.
    static func month(at top: Day) -> Day { (top + 17).firstOfMonth }

    /// The day to act on when nothing is selected: today if it shows, or the first day on
    /// screen of the month the view is about.
    static func focus(at top: Day, today: Day) -> Day {
        let month = month(at: top)
        if today.firstOfMonth == month, visibleDays(from: top).contains(today) { return today }
        return max(month, top)
    }

    /// The top row that brings `day` on screen with the least movement.
    static func top(revealing day: Day, from top: Day, in context: DateContext) -> Day {
        guard !visibleDays(from: top).contains(day) else { return top }
        let week = context.startOfWeek(containing: day)
        return day < top ? week : week - (days - 7)
    }

    /// The days to have loaded. It keeps `loaded` until the screen gets close to its end, so
    /// events are there before they scroll into view and most rows load nothing.
    static func daysToLoad(from top: Day, loaded: Range<Day>) -> Range<Day> {
        let visible = visibleDays(from: top)
        if loaded.lowerBound <= visible.lowerBound - 21, loaded.upperBound >= visible.upperBound + 21 {
            return loaded
        }
        return visible.lowerBound - 63..<visible.upperBound + 63
    }
}

/// Where weeks lie in a tall scroll view. Rows have one height, so positions are computed,
/// not estimated as a lazy stack does.
nonisolated struct WeekColumn: Equatable, Sendable {
    /// About ten years each way. The column is rebuilt around the screen near its ends.
    private static let reach = 520

    let first: Day
    /// With the week it was built around at the top, the screen is in the middle.
    var count: Int { 2 * Self.reach + MonthScroll.rows }

    init(around week: Day) { first = week - 7 * Self.reach }

    func offset(of week: Day, rowHeight: CGFloat) -> CGFloat {
        CGFloat(first.distance(to: week) / 7) * rowHeight
    }

    /// The week whose row is nearest to `offset`.
    func week(at offset: CGFloat, rowHeight: CGFloat) -> Day {
        first + 7 * min(max(Int((offset / rowHeight).rounded()), 0), count - MonthScroll.rows)
    }

    /// Whether there is plenty of room to scroll on from `week`.
    func hasRoom(around week: Day) -> Bool {
        (20...count - 20).contains(first.distance(to: week) / 7)
    }

    /// The rows to draw for the week at the top: those on screen, and a few to scroll to.
    static func rows(around top: Day) -> Range<Day> { top - 14..<top + 7 * (MonthScroll.rows + 2) }
}
