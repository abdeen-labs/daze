import Foundation

/// The dates a small calendar of one month shows: whole weeks, as many as the month needs.
nonisolated struct MonthGrid: Equatable, Sendable {
    /// The month's own days.
    let month: Range<Day>
    /// The first day of each week row.
    let weekStarts: [Day]

    init(containing day: Day, in context: DateContext) {
        let first = day.firstOfMonth
        month = first..<first.adding(months: 1)
        weekStarts = Array(
            stride(from: context.startOfWeek(containing: first), to: month.upperBound, by: 7))
    }

    /// Every day on screen, including the ends of the neighboring months.
    var days: Range<Day> {
        weekStarts[0]..<weekStarts[weekStarts.count - 1] + 7
    }
}
