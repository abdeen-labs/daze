import Foundation

/// iOS calendar view modes in dock display order.
nonisolated enum PhoneViewMode: String, CaseIterable, Identifiable, Sendable {
    case day
    case week
    case month
    case agenda

    var id: Self { self }

    var showsGrid: Bool { self == .day || self == .week }

    /// Relative time span order used to determine zoom-in vs. zoom-out transitions.
    var reach: Int {
        switch self {
        case .day: 0
        case .week: 1
        case .agenda: 2
        case .month: 3
        }
    }

    var label: LocalizedStringResource {
        switch self {
        case .day: "Day"
        case .week: "Week"
        case .month: "Month"
        case .agenda: LocalizedStringResource("List", comment: "Agenda list view label.")
        }
    }

    var icon: DazeIcon {
        switch self {
        case .day: .day
        case .week: .week
        case .month: .month
        case .agenda: .list
        }
    }
}

/// Current navigation state in the calendar: view mode and anchor day.
/// `day` is on the current page, and switching views preserves it.
nonisolated struct PhonePosition: Equatable, Sendable {
    /// Minimum container width that switches month view and week grid to regular density.
    static let wideWidth: CGFloat = 600

    var mode: PhoneViewMode
    var day: Day

    /// Number of time-grid columns, or nil for month/agenda modes.
    var columnCount: Int? {
        switch mode {
        case .day: 1
        case .week: 7
        case .month, .agenda: nil
        }
    }

    /// Day range for the active page of a time grid.
    func page(in context: DateContext) -> Range<Day> {
        switch mode {
        case .week:
            let first = context.startOfWeek(containing: day)
            return first..<first + 7
        case .day, .month, .agenda:
            return day..<day + 1
        }
    }

    /// Returns the position shifted by `pages`, preserving the column index.
    func turned(by pages: Int) -> PhonePosition {
        var turned = self
        turned.day = day + pages * (columnCount ?? 1)
        return turned
    }

    /// Range to keep loaded around a page of the time grid (month and agenda manage their own).
    /// Keeps `loaded` while it covers two pages on each side, and otherwise loads six, because
    /// every load lays out the pages again and would stall a page turn.
    func daysToLoad(in context: DateContext, loaded: Range<Day>) -> Range<Day> {
        let page = page(in: context)
        func days(reaching pages: Int) -> Range<Day> {
            let reach = pages * page.lowerBound.distance(to: page.upperBound)
            return page.lowerBound - reach..<page.upperBound + reach
        }
        let needed = days(reaching: 2)
        return loaded.lowerBound <= needed.lowerBound && loaded.upperBound >= needed.upperBound
            ? loaded : days(reaching: 6)
    }

    /// Candidate header titles for the current page, ordered longest to shortest. Omits the year
    /// when it matches `today` and in the shortest fallback.
    func titles(today: Day, in context: DateContext) -> [String] {
        let page = page(in: context)
        let (first, last) = (page.lowerBound, page.upperBound - 1)
        let year = today.components.year
        let (wide, short) = (context.style.month(.wide), context.style.month(.abbreviated))
        if first.firstOfMonth == last.firstOfMonth {
            return first.components.year == year
                ? [context.format(first, wide), context.format(first, short)]
                : [context.format(first, wide.year()), context.format(first, short.year())]
        }
        let months = "\(context.format(first, short)) – \(context.format(last, short))"
        if first.components.year == year, last.components.year == year { return [months] }
        let interval = Date.IntervalFormatStyle(
            locale: context.calendar.locale ?? .current, calendar: context.calendar,
            timeZone: context.calendar.timeZone)
        let dates = context.date(on: first, hour: 12)..<context.date(on: last, hour: 12)
        return [dates.formatted(interval.month(.abbreviated).year()), months]
    }
}

nonisolated extension DateContext {
    /// Formats a day heading as "Wednesday 13", or "Wednesday, January 13" when `namingMonth` is
    /// true.
    func heading(of day: Day, namingMonth: Bool) -> String {
        if namingMonth { return format(day, style.weekday(.wide).month(.wide).day()) }
        let (weekday, number) = (format(day, style.weekday(.wide)), format(day, style.day()))
        return String(localized: "\(weekday) \(number)", comment: "Heading with weekday and day of month.")
    }
}
