import Foundation

/// The ways to look at the calendar on iPhone, in the order the dock has them.
nonisolated enum PhoneViewMode: String, CaseIterable, Identifiable, Sendable {
    case day
    /// Three days side by side, or a whole week where there is room for one.
    case days
    case month
    case agenda

    var id: Self { self }

    func label(isWide: Bool) -> LocalizedStringResource {
        switch self {
        case .day: "Day"
        case .days: isWide ? "Week" : "3 days"
        case .month: "Month"
        case .agenda: LocalizedStringResource("List", comment: "The view that lists events by day.")
        }
    }

    var icon: DazeIcon {
        switch self {
        case .day: .day
        case .days: .week
        case .month: .month
        case .agenda: .list
        }
    }
}

/// Current navigation state in the calendar: view mode and anchor day.
/// In month view `day` is the selected day; elsewhere it is the first day of the page.
/// Rotation or switching views preserves `day`.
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

    /// Default day for a new event: today when visible, except in month view where a day is selected.
    func dayForNewEvent(today: Day, in context: DateContext) -> Day {
        mode != .month && page(in: context).contains(today) ? today : day
    }

    /// The heading of the screen. The year is left out when it is this one.
    func title(today: Day, in context: DateContext) -> String {
        switch mode {
        case .day, .agenda:
            return context.shortName(of: day)
        case .month:
            return Self.month(day, today, in: context)
        case .days:
            let page = page(in: context)
            let (first, last) = (page.lowerBound, page.upperBound - 1)
            if first.firstOfMonth == last.firstOfMonth {
                return Self.month(first, today, in: context)
            }
            if [first, last].allSatisfy({ $0.components.year == today.components.year }) {
                let names = [first, last].map {
                    context.format($0, context.style.month(.abbreviated))
                }
                return "\(names[0]) – \(names[1])"
            }
            let interval = Date.IntervalFormatStyle(
                locale: context.calendar.locale ?? .current, calendar: context.calendar,
                timeZone: context.calendar.timeZone)
            return (context.date(on: first, hour: 12)..<context.date(on: last, hour: 12))
                .formatted(interval.month(.abbreviated).year())
        }
    }

    /// The month under a title that names only a day.
    func subtitle(today: Day, in context: DateContext) -> String {
        Self.month(day, today, in: context)
    }

    private static func month(_ day: Day, _ today: Day, in context: DateContext) -> String {
        let style = context.style.month(.wide)
        return context.format(
            day, day.components.year == today.components.year ? style : style.year())
    }
}

nonisolated extension DateContext {
    /// "Wednesday 13"
    func shortName(of day: Day) -> String {
        let (weekday, number) = (format(day, style.weekday(.wide)), format(day, style.day()))
        return String(localized: "\(weekday) \(number)", comment: "A heading: the weekday, then the day of the month.")
    }

    /// The same, with the month for a day in another month, and the year in another year.
    func name(of day: Day, near other: Day) -> String {
        if day.firstOfMonth == other.firstOfMonth { return shortName(of: day) }
        let style = style.weekday(.wide).month(.wide).day()
        return format(day, day.components.year == other.components.year ? style : style.year())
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
