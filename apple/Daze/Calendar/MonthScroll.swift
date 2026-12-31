import Foundation

/// Layout and prefetch calculations for the continuous week-by-week month scroll view,
/// keyed by the first day of the top visible row.
nonisolated enum MonthScroll {
    /// Visible week rows; 6 fits every possible month layout starting from its first week.
    static let rows = 6
    private static let days = 7 * rows

    /// Top row start day when navigating to the month containing `day`.
    static func top(for day: Day, in context: DateContext) -> Day {
        context.startOfWeek(containing: day.firstOfMonth)
    }

    static func visibleDays(from top: Day) -> Range<Day> { top..<top + days }

    /// First day of the dominant visible month, sampled at the midpoint of the third row.
    /// Guarantees an opened month matches and transitions as the next month fills most rows.
    static func month(at top: Day) -> Day { (top + 17).firstOfMonth }

    /// Default target day when nothing is selected: today if visible in the dominant month,
    /// otherwise the first visible day of that month.
    static func focus(at top: Day, today: Day) -> Day {
        let month = month(at: top)
        if today.firstOfMonth == month, visibleDays(from: top).contains(today) { return today }
        return max(month, top)
    }

    /// Top row start day that scrolls `day` into view with minimal movement.
    static func top(revealing day: Day, from top: Day, in context: DateContext) -> Day {
        guard !visibleDays(from: top).contains(day) else { return top }
        let week = context.startOfWeek(containing: day)
        return day < top ? week : week - (days - 7)
    }

    /// Returns the day range to keep loaded. Reuses `loaded` until within 3 weeks of either
    /// edge, then expands by 9 weeks on each side to prefetch ahead of scrolling.
    static func daysToLoad(from top: Day, loaded: Range<Day>) -> Range<Day> {
        let visible = visibleDays(from: top)
        if loaded.lowerBound <= visible.lowerBound - 21, loaded.upperBound >= visible.upperBound + 21 {
            return loaded
        }
        return visible.lowerBound - 63..<visible.upperBound + 63
    }
}

/// Maps weeks to vertical offsets in a fixed-height scroll container, avoiding lazy-stack
/// height estimation drift.
nonisolated struct WeekColumn: Equatable, Sendable {
    /// Number of weeks buffered in each direction (~10 years); recentered near either end.
    private static let reach = 520

    let first: Day
    /// Total row count, centered on the anchor week.
    var count: Int { 2 * Self.reach + MonthScroll.rows }

    init(around week: Day) { first = week - 7 * Self.reach }

    func offset(of week: Day, rowHeight: CGFloat) -> CGFloat {
        CGFloat(first.distance(to: week) / 7) * rowHeight
    }

    /// Returns the week start day whose row is nearest to `offset`.
    func week(at offset: CGFloat, rowHeight: CGFloat) -> Day {
        first + 7 * min(max(Int((offset / rowHeight).rounded()), 0), count - MonthScroll.rows)
    }

    /// Returns false when `week` is within 20 weeks of either end of the column.
    func hasRoom(around week: Day) -> Bool {
        (20...count - 20).contains(first.distance(to: week) / 7)
    }

    /// Range of week days to render: visible rows plus a 2-week buffer above and below.
    static func rows(around top: Day) -> Range<Day> { top - 14..<top + 7 * (MonthScroll.rows + 2) }
}
