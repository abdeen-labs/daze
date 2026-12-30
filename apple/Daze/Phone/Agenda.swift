import DazeFFI
import Foundation

/// Events listed by day. An event is under every day it touches, with the part of its time
/// that matters there.
nonisolated struct Agenda: Equatable, Sendable {
    enum Time: Equatable, Sendable {
        /// The whole of this day, whether the event is an all-day one or a timed one that
        /// began earlier and ends later.
        case allDay
        /// Starts and ends on this day.
        case range(start: Int64, end: Int64)
        case from(Int64)
        case until(Int64)
    }

    struct Row: Equatable, Identifiable, Sendable {
        let occurrence: OccurrenceView
        let day: Day
        let time: Time

        var id: String { "\(day.number)/\(occurrence.id)" }
    }

    struct Section: Equatable, Identifiable, Sendable {
        let day: Day
        let rows: [Row]

        var id: Day { day }
    }

    let sections: [Section]

    /// Days without events are left out, except those in `always`.
    init(
        of occurrences: [OccurrenceView], on days: Range<Day>, always: Set<Day> = [],
        in context: DateContext
    ) {
        var rows: [Day: [Row]] = [:]
        for occurrence in occurrences {
            let touched = occurrence.days(in: context)
            let shown = touched.clamped(to: days.lowerBound...days.upperBound - 1)
            guard touched.overlaps(shown) else { continue }
            for day in shown {
                let time = Self.time(of: occurrence, on: day, touching: touched)
                rows[day, default: []].append(Row(occurrence: occurrence, day: day, time: time))
            }
        }
        for day in always where days.contains(day) { rows[day] = rows[day] ?? [] }
        sections = rows.sorted { $0.key < $1.key }.map { day, rows in
            Section(day: day, rows: rows.sorted(by: Self.precedes))
        }
    }

    private static func time(
        of occurrence: OccurrenceView, on day: Day, touching days: ClosedRange<Day>
    ) -> Time {
        guard occurrence.allDay == nil else { return .allDay }
        return switch (day == days.lowerBound, day == days.upperBound) {
        case (true, true): .range(start: occurrence.startMs, end: occurrence.endMs)
        case (true, false): .from(occurrence.startMs)
        case (false, true): .until(occurrence.endMs)
        case (false, false): .allDay
        }
    }

    /// What lasts all day, then what carries over from the day before, then the rest by start.
    private static func precedes(_ a: Row, _ b: Row) -> Bool {
        let (first, second) = (rank(a.time), rank(b.time))
        if first != second { return first < second }
        if a.occurrence.startMs != b.occurrence.startMs {
            return a.occurrence.startMs < b.occurrence.startMs
        }
        return a.occurrence.id < b.occurrence.id
    }

    private static func rank(_ time: Time) -> Int {
        switch time {
        case .allDay: 0
        case .until: 1
        case .range, .from: 2
        }
    }
}

extension Agenda.Time {
    func wording(in context: DateContext) -> String {
        switch self {
        case .allDay: String(localized: "All day")
        case .range(let start, let end):
            context.timeRange(startMs: start, endMs: end)
        case .from(let start):
            String(localized: "From \(context.time(ms: start))", comment: "An event that ends on a later day. The variable is a time.")
        case .until(let end):
            String(localized: "Until \(context.time(ms: end))", comment: "An event that began on an earlier day. The variable is a time.")
        }
    }
}

nonisolated extension DateContext {
    /// Two times on one day: "9:00 – 9:30 AM". An event of no length has one time.
    func timeRange(startMs: Int64, endMs: Int64) -> String {
        guard endMs > startMs else { return time(ms: startMs) }
        let style = Date.IntervalFormatStyle(
            locale: calendar.locale ?? .current, calendar: calendar, timeZone: calendar.timeZone)
        return (Date(ms: startMs)..<Date(ms: endMs)).formatted(style.hour().minute())
    }
}
