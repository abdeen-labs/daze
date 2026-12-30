import Foundation

/// The ways to look at the calendar on iPhone.
nonisolated enum PhoneViewMode: String, CaseIterable, Identifiable, Sendable {
    case month
    /// Three days side by side, or a whole week where there is room for one.
    case days
    case day
    case agenda

    var id: Self { self }

    func label(isWide: Bool) -> LocalizedStringResource {
        switch self {
        case .month: "Month"
        case .days: isWide ? "Week" : "3 Days"
        case .day: "Day"
        case .agenda: "Agenda"
        }
    }

    var systemImage: String {
        switch self {
        case .month: "square.grid.3x3"
        case .days: "rectangle.split.3x1"
        case .day: "rectangle.portrait"
        case .agenda: "list.bullet"
        }
    }
}

/// Where the person is in the calendar: a way of looking at it and the one day everything
/// is about. In the month that is the selected day, and elsewhere the first day of the page.
/// Turning the phone or choosing another view keeps the day.
nonisolated struct PhonePosition: Equatable, Sendable {
    /// Wide enough for seven columns of events.
    static let wideWidth: CGFloat = 600

    var mode: PhoneViewMode
    var day: Day
    var isWide = false

    /// The columns of the time grid. Nil where there is none.
    var columnCount: Int? {
        switch mode {
        case .day: 1
        case .days: isWide ? 7 : 3
        case .month, .agenda: nil
        }
    }

    /// The days of the page on screen: a month's own days, or the grid's columns.
    func page(in context: DateContext) -> Range<Day> {
        switch mode {
        case .month:
            let first = day.firstOfMonth
            return first..<first.adding(months: 1)
        case .days where isWide:
            let first = context.startOfWeek(containing: day)
            return first..<first + 7
        case .day, .days, .agenda:
            return day..<day + (columnCount ?? 1)
        }
    }

    /// The first days of the pages from `count` before this one to `count` after it.
    func pages(around count: Int, in context: DateContext) -> [Day] {
        let first = page(in: context).lowerBound
        return (-count...count).map { offset in
            mode == .month
                ? first.adding(months: offset) : first + offset * (columnCount ?? 1)
        }
    }

    /// The position once the page that starts on `first` was swiped to. A month opens on
    /// today or its first day; a week keeps the weekday.
    func turned(to first: Day, today: Day, in context: DateContext) -> PhonePosition {
        let current = page(in: context)
        guard first != current.lowerBound else { return self }
        var turned = self
        if mode == .month {
            turned.day = first
            if turned.page(in: context).contains(today) { turned.day = today }
        } else {
            turned.day = day + current.lowerBound.distance(to: first)
        }
        return turned
    }

    /// The days to have loaded, so that the pages on both sides are ready to swipe to.
    /// The agenda keeps its own range.
    func daysToLoad(in context: DateContext) -> Range<Day> {
        let page = page(in: context)
        guard mode == .month else {
            let count = page.lowerBound.distance(to: page.upperBound)
            return page.lowerBound - 2 * count..<page.upperBound + 2 * count
        }
        let before = MonthGrid(containing: page.lowerBound - 1, in: context).days
        // Every month is drawn with six weeks.
        return before.lowerBound..<PhoneMonth(containing: page.upperBound, in: context).days.upperBound
    }

    /// The day a new event goes on: today when it is on screen, except in the month, where
    /// the person chose a day.
    func dayForNewEvent(today: Day, in context: DateContext) -> Day {
        mode != .month && page(in: context).contains(today) ? today : day
    }

    func title(in context: DateContext) -> String {
        let style = context.style
        switch mode {
        case .month:
            return context.format(day, style.month(.wide).year())
        case .day:
            return context.format(day, style.month(.wide).year())
        case .days:
            let page = page(in: context)
            let (first, last) = (page.lowerBound, page.upperBound - 1)
            if first.firstOfMonth == last.firstOfMonth {
                return context.format(first, style.month(.wide).year())
            }
            let interval = Date.IntervalFormatStyle(
                locale: context.calendar.locale ?? .current, calendar: context.calendar,
                timeZone: context.calendar.timeZone)
            return (context.date(on: first, hour: 12)..<context.date(on: last, hour: 12))
                .formatted(interval.month(.abbreviated).year())
        case .agenda:
            return String(localized: "Agenda")
        }
    }
}

/// A month as the iPhone draws it: always six weeks, so the page keeps its height.
nonisolated struct PhoneMonth: Equatable, Sendable {
    let month: Range<Day>
    let days: Range<Day>

    init(containing day: Day, in context: DateContext) {
        let grid = MonthGrid(containing: day, in: context)
        month = grid.month
        days = grid.weekStarts[0]..<grid.weekStarts[0] + 42
    }

    var weekStarts: [Day] { (0..<6).map { days.lowerBound + $0 * 7 } }
}
