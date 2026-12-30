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

    /// The period in words: "Wednesday, January 13", "January 10 – 16", or "January 2027". Only a
    /// month always has its year; the others leave out the current one.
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

    /// A shorter title for a narrow window: "Wed, Jan 13", "Jan 10 – 16", or "Jan 2027".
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
            // An interval across two years always has both.
            let style = context.style.month(.abbreviated).day()
            return "\(context.format(first, style)) – \(context.format(last, style))"
        }
    }
}
