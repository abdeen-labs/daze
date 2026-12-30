import Foundation

/// The three ways to look at the calendar, and what each one's period is.
nonisolated enum ViewMode: String, CaseIterable, Identifiable, Sendable {
    case day, week, month

    var id: Self { self }

    var label: LocalizedStringResource {
        switch self {
        case .day: "Day"
        case .week: "Week"
        case .month: "Month"
        }
    }

    /// The days that make up the period around `day`: the day, its week, or its month.
    func period(containing day: Day, in context: DateContext) -> Range<Day> {
        switch self {
        case .day:
            return day..<day + 1
        case .week:
            let start = context.startOfWeek(containing: day)
            return start..<start + 7
        case .month:
            let start = day.firstOfMonth
            return start..<start.adding(months: 1)
        }
    }

    /// The days on screen, which for a month include the ends of its neighbors.
    func visibleDays(containing day: Day, in context: DateContext) -> Range<Day> {
        self == .month
            ? MonthGrid(containing: day, in: context).days
            : period(containing: day, in: context)
    }

    /// The same place in the period `offset` periods away.
    func moving(_ day: Day, by offset: Int) -> Day {
        switch self {
        case .day: day + offset
        case .week: day + offset * 7
        case .month: day.adding(months: offset)
        }
    }

    /// Window title, e.g. "Tuesday, December 29, 2026", "Dec 27, 2026 – Jan 2, 2027", or
    /// "January 2027".
    func title(for day: Day, in context: DateContext) -> String {
        switch self {
        case .day:
            return context.format(day, context.style.weekday(.wide).month(.wide).day().year())
        case .month:
            return context.format(day, context.style.month(.wide).year())
        case .week:
            let week = period(containing: day, in: context)
            let first = context.date(on: week.lowerBound, hour: 12)
            let last = context.date(on: week.upperBound - 1, hour: 12)
            let style = Date.IntervalFormatStyle(
                locale: context.calendar.locale ?? .current, calendar: context.calendar,
                timeZone: context.calendar.timeZone)
            return (first..<last).formatted(style.month(.abbreviated).day().year())
        }
    }
}
