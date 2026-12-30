import Foundation

/// The user's locale, time zone, and first weekday, plus timestamp/date conversions using them.
/// Views read this from `SystemClock.context`.
///
/// Dates are always Gregorian to match the engine's representation.
nonisolated struct DateContext: Equatable, Sendable {
    let calendar: Calendar

    init(timeZone: TimeZone, locale: Locale, firstWeekday: Int) {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        calendar.locale = locale
        calendar.firstWeekday = firstWeekday
        self.calendar = calendar
    }

    /// Current system locale, time zone, and first weekday.
    static var current: DateContext {
        DateContext(
            timeZone: .current, locale: .current, firstWeekday: Calendar.current.firstWeekday)
    }

    // MARK: Instants and dates

    func day(at date: Date) -> Day {
        let parts = calendar.dateComponents([.year, .month, .day], from: date)
        return Day(year: parts.year!, month: parts.month!, day: parts.day!)
    }

    func day(atMs ms: Int64) -> Day {
        day(at: Date(ms: ms))
    }

    /// First instant of a day (which may differ from 00:00 on daylight saving transitions).
    func start(of day: Day) -> Date {
        let parts = day.components
        let noon = calendar.date(
            from: DateComponents(year: parts.year, month: parts.month, day: parts.day, hour: 12))!
        return calendar.startOfDay(for: noon)
    }

    func date(on day: Day, hour: Int, minute: Int = 0) -> Date {
        let parts = day.components
        return calendar.date(
            from: DateComponents(
                year: parts.year, month: parts.month, day: parts.day, hour: hour, minute: minute))!
    }

    /// Millisecond timestamp range spanning the given days.
    func instants(in days: Range<Day>) -> Range<Int64> {
        start(of: days.lowerBound).ms..<start(of: days.upperBound).ms
    }

    // MARK: Weeks

    func startOfWeek(containing day: Day) -> Day {
        day - (day.weekday - calendar.firstWeekday + 7) % 7
    }

    func isWeekend(_ day: Day) -> Bool {
        calendar.isDateInWeekend(start(of: day))
    }

    // MARK: Formatting

    /// A date style in this context's zone and locale. Add the fields to show:
    /// `context.style.month(.wide).year()`.
    var style: Date.FormatStyle {
        Date.FormatStyle(locale: calendar.locale ?? .current, calendar: calendar,
                         timeZone: calendar.timeZone)
    }

    func format(_ day: Day, _ style: Date.FormatStyle) -> String {
        date(on: day, hour: 12).formatted(style)
    }

    func time(ms: Int64) -> String {
        Date(ms: ms).formatted(style.hour().minute())
    }

    /// Compact time format for month chips: "9 AM" on the hour, "9:30 AM" otherwise, or "09:00"
    /// on a 24-hour clock.
    func compactTime(ms: Int64) -> String {
        let date = Date(ms: ms)
        let cycle = calendar.locale?.hourCycle
        let usesDayPeriod = cycle == .oneToTwelve || cycle == .zeroToEleven
        let onTheHour = calendar.component(.minute, from: date) == 0
        return usesDayPeriod && onTheHour
            ? date.formatted(style.hour()) : date.formatted(style.hour().minute())
    }
}

nonisolated extension Date {
    init(ms: Int64) {
        self.init(timeIntervalSince1970: Double(ms) / 1000)
    }

    var ms: Int64 {
        Int64((timeIntervalSince1970 * 1000).rounded())
    }
}
