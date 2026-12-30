import DazeFFI
import Foundation

/// Calendar date with no time or time zone, stored as a day offset so ranges, offsets, and
/// column math use plain integer arithmetic unaffected by daylight saving time.
nonisolated struct Day: Hashable, Comparable, Strideable, Identifiable, Sendable {
    /// Days since January 1, 1970.
    let number: Int

    var id: Int { number }

    init(number: Int) {
        self.number = number
    }

    init(year: Int, month: Int, day: Int) {
        let date = Self.utc.date(from: DateComponents(year: year, month: month, day: day))!
        number = Int((date.timeIntervalSince1970 / 86_400).rounded(.down))
    }

    init(_ date: LocalDate) {
        self.init(year: Int(date.year), month: Int(date.month), day: Int(date.day))
    }

    var localDate: LocalDate {
        let parts = components
        return LocalDate(
            year: Int32(parts.year), month: Int32(parts.month), day: Int32(parts.day))
    }

    var components: (year: Int, month: Int, day: Int) {
        let date = Date(timeIntervalSince1970: Double(number) * 86_400)
        let parts = Self.utc.dateComponents([.year, .month, .day], from: date)
        return (parts.year!, parts.month!, parts.day!)
    }

    /// 1 is Sunday and 7 is Saturday, as in `Calendar`.
    var weekday: Int {
        // January 1, 1970 was a Thursday (5).
        let index = (number + 4) % 7
        return (index < 0 ? index + 7 : index) + 1
    }

    var firstOfMonth: Day {
        self - (components.day - 1)
    }

    /// Advances by `months`, clamping to the last day of shorter target months.
    func adding(months: Int) -> Day {
        let date = Date(timeIntervalSince1970: Double(number) * 86_400)
        let moved = Self.utc.date(byAdding: .month, value: months, to: date)!
        return Day(number: Int((moved.timeIntervalSince1970 / 86_400).rounded(.down)))
    }

    static func < (a: Day, b: Day) -> Bool { a.number < b.number }
    static func + (day: Day, count: Int) -> Day { Day(number: day.number + count) }
    static func - (day: Day, count: Int) -> Day { Day(number: day.number - count) }

    func distance(to other: Day) -> Int { other.number - number }
    func advanced(by count: Int) -> Day { self + count }

    private static let utc: Calendar = {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = .gmt
        return calendar
    }()
}
