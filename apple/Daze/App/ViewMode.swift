import Foundation

/// macOS calendar view modes and their period calculations.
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

    /// Next narrower view mode (zooming in), or nil when already in day view.
    var closer: ViewMode? {
        switch self {
        case .day: nil
        case .week: .day
        case .month: .week
        }
    }

    /// Next wider view mode (zooming out), or nil when already in month view.
    var wider: ViewMode? {
        switch self {
        case .day: .week
        case .week: .month
        case .month: nil
        }
    }

    /// Returns the day, week, or month range containing `day`.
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

    /// Visible day range when opening on `day`, including full-week rows for month view.
    func visibleDays(containing day: Day, in context: DateContext) -> Range<Day> {
        self == .month
            ? MonthScroll.visibleDays(from: MonthScroll.top(for: day, in: context))
            : period(containing: day, in: context)
    }

    /// Shifts `day` forward or backward by `offset` periods.
    func moving(_ day: Day, by offset: Int) -> Day {
        switch self {
        case .day: day + offset
        case .week: day + offset * 7
        case .month: day.adding(months: offset)
        }
    }

    /// Formatted period title (e.g., "Wednesday, January 13", "January 10 – 16", "January 2027").
    /// Month titles always include the year; day and week titles omit the current year.
    func title(for day: Day, today: Day, in context: DateContext) -> String {
        let days = period(containing: day, in: context)
        let isThisYear = [days.lowerBound, days.upperBound - 1].allSatisfy {
            $0.components.year == today.components.year
        }
        switch self {
        case .day:
            let style = context.style.weekday(.wide).month(.wide).day()
            return context.format(day, isThisYear ? style : style.year())
        case .month:
            return context.format(day, context.style.month(.wide).year())
        case .week:
            let isOneMonth = days.lowerBound.firstOfMonth == (days.upperBound - 1).firstOfMonth
            return Self.interval(
                days, in: context, month: isOneMonth ? .wide : .abbreviated, hasYear: !isThisYear)
        }
    }

    private static func interval(
        _ days: Range<Day>, in context: DateContext,
        month: Date.IntervalFormatStyle.Symbol.Month, hasYear: Bool = false
    ) -> String {
        let first = context.date(on: days.lowerBound, hour: 12)
        let last = context.date(on: days.upperBound - 1, hour: 12)
        let style = Date.IntervalFormatStyle(
            locale: context.calendar.locale ?? .current, calendar: context.calendar,
            timeZone: context.calendar.timeZone
        ).month(month).day()
        return (first..<last).formatted(hasYear ? style.year() : style)
    }

    /// Abbreviated period title for narrow windows (e.g., "Wed, Jan 13", "Jan 10 – 16", "Jan 2027").
    func shortTitle(for day: Day, in context: DateContext) -> String {
        switch self {
        case .day:
            return context.format(day, context.style.weekday(.abbreviated).month(.abbreviated).day())
        case .month:
            return context.format(day, context.style.month(.abbreviated).year())
        case .week:
            let days = period(containing: day, in: context)
            let (first, last) = (days.lowerBound, days.upperBound - 1)
            guard first.components.year != last.components.year else {
                return Self.interval(days, in: context, month: .abbreviated)
            }
            // DateIntervalFormatStyle always includes both years across a year boundary; format manually to stay compact.
            let style = context.style.month(.abbreviated).day()
            return "\(context.format(first, style)) – \(context.format(last, style))"
        }
    }
}
