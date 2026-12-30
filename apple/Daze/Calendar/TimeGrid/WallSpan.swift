import DazeFFI
import Foundation

/// A stretch of clock time, as the day and week views draw it: minutes on the wall clock,
/// counted from the midnight that starts January 1, 1970.
///
/// The time grid has 24 hours in every day, so daylight saving changes don't show in it:
/// - Where an hour is skipped, nothing starts or ends inside it. An event that spans it
///   looks an hour longer than it lasts, but starts and ends at the right labels.
/// - Where an hour repeats, both passes share one place in the grid. Events from the two
///   passes sit side by side, and an event that spans the change looks an hour shorter than
///   it lasts, again with the right labels.
/// - An event that runs from the first pass into the second can end at or before the clock
///   time it started. It is drawn from its start for as long as it really lasts.
nonisolated struct WallSpan: Equatable, Sendable {
    static let minutesPerDay = 1440

    var start: Int
    /// Exclusive.
    var end: Int

    var minutes: Int { end - start }
    var startDay: Day { Self.day(of: start) }

    static func day(of wallMinutes: Int) -> Day {
        Day(number: Int((Double(wallMinutes) / Double(minutesPerDay)).rounded(.down)))
    }

    static func minutes(at day: Day, minute: Int) -> Int {
        day.number * minutesPerDay + minute
    }

    /// The part of an event on one day.
    struct Piece: Equatable, Sendable {
        let occurrenceID: String
        let day: Day
        /// Minutes after midnight, 0 to 1440.
        let start: Int
        let end: Int
        /// The event began on an earlier day, or goes on into a later one.
        let continuesBefore: Bool
        let continuesAfter: Bool
    }

    /// Splits the span at each midnight, keeping the parts in `days`.
    func pieces(of occurrenceID: String, in days: Range<Day>) -> [Piece] {
        // A span of no length still shows, on the day it starts.
        let last = Self.day(of: max(start, end - 1))
        guard startDay < days.upperBound, last >= days.lowerBound else { return [] }
        return (max(startDay, days.lowerBound)...min(last, days.upperBound - 1)).map { day in
            let midnight = Self.minutes(at: day, minute: 0)
            return Piece(
                occurrenceID: occurrenceID, day: day, start: max(0, start - midnight),
                end: min(Self.minutesPerDay, end - midnight), continuesBefore: day > startDay,
                continuesAfter: day < last)
        }
    }
}

nonisolated extension DateContext {
    /// Where an instant sits on the wall clock.
    func wallMinutes(at date: Date) -> Int {
        let parts = calendar.dateComponents([.year, .month, .day, .hour, .minute], from: date)
        return WallSpan.minutes(
            at: Day(year: parts.year!, month: parts.month!, day: parts.day!),
            minute: parts.hour! * 60 + parts.minute!)
    }

    func wallSpan(from startDate: Date, to endDate: Date) -> WallSpan {
        let start = wallMinutes(at: startDate)
        let end = wallMinutes(at: endDate)
        let elapsed = max(0, Int(endDate.timeIntervalSince(startDate) / 60))
        return WallSpan(start: start, end: end > start ? end : start + elapsed)
    }

    /// The instants a span chosen on the grid stands for. A time in a skipped hour moves
    /// later by the size of the gap, and one in a repeated hour means the first pass, as in
    /// the engine.
    func instants(of span: WallSpan) -> Range<Date> {
        let start = date(atWallMinutes: span.start)
        let end = date(atWallMinutes: span.end)
        // A skipped hour can bring the end to the start or before it.
        return start..<(end > start ? end : start + Double(span.minutes) * 60)
    }

    private func date(atWallMinutes minutes: Int) -> Date {
        let day = WallSpan.day(of: minutes)
        let minute = minutes - WallSpan.minutes(at: day, minute: 0)
        return date(on: day, hour: minute / 60, minute: minute % 60)
    }

    // MARK: Words

    /// The same locale in GMT, where every clock time exists exactly once.
    private var clockOnly: DateContext {
        DateContext(
            timeZone: .gmt, locale: calendar.locale ?? .current,
            firstWeekday: calendar.firstWeekday)
    }

    /// The labels of the lines for hours 1 to 23. Every day has the same ones.
    var hourLabels: [String] {
        let context = clockOnly
        return (1..<24).map { context.compactTime(ms: Int64($0) * 3_600_000) }
    }

    /// A span's times, for the block being dragged: "9:15 – 10:00 AM".
    func timeDescription(of span: WallSpan) -> String {
        let context = clockOnly
        let start = Date(timeIntervalSince1970: Double(span.start) * 60)
        let end = Date(timeIntervalSince1970: Double(span.end) * 60)
        guard WallSpan.day(of: span.end) == span.startDay else {
            // An interval that reaches another day would include the dates.
            return "\(context.time(ms: start.ms)) – \(context.time(ms: end.ms))"
        }
        let style = Date.IntervalFormatStyle(
            locale: context.calendar.locale ?? .current, calendar: context.calendar,
            timeZone: .gmt)
        return (start..<end).formatted(style.hour().minute())
    }
}

nonisolated extension OccurrenceView {
    func wallSpan(in context: DateContext) -> WallSpan {
        context.wallSpan(from: Date(ms: startMs), to: Date(ms: endMs))
    }

    /// The start and end times without dates, for a block in the grid.
    func timeOfDay(in context: DateContext) -> String {
        days(in: context).count == 1
            ? timeDescription(in: context)
            : "\(context.time(ms: startMs)) – \(context.time(ms: endMs))"
    }
}
