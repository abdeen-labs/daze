import DazeFFI
import Foundation

/// Events grouped by day. Multi-day events appear under each day they span, with the relevant time
/// portion for that day.
nonisolated struct Agenda: Equatable, Sendable {
    enum Time: Equatable, Sendable {
        /// Spans the entire day (all-day event or middle day of a multi-day timed event).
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

    /// Empty days are omitted unless included in `always`.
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

    /// Sort order: all-day events, multi-day continuations from earlier days, then timed events by start.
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

nonisolated extension Agenda.Time {
    func wording(in context: DateContext) -> String {
        switch self {
        case .allDay: String(localized: "All day")
        case .range(let start, let end):
            context.timeRange(startMs: start, endMs: end)
        case .from(let start):
            String(localized: "From \(context.time(ms: start))", comment: "Event ending on a later day; placeholder is the start time.")
        case .until(let end):
            String(localized: "Until \(context.time(ms: end))", comment: "Event starting on an earlier day; placeholder is the end time.")
        }
    }
}

nonisolated extension Agenda.Time {
    /// Compact time label for the narrow leading column.
    func shortWording(in context: DateContext) -> String {
        switch self {
        case .allDay: String(localized: "All day")
        case .range(let start, _), .from(let start): context.compactTime(ms: start)
        case .until(let end):
            String(localized: "to \(context.compactTime(ms: end))", comment: "End time of an event starting on an earlier day, shown in a narrow column.")
        }
    }

    /// Start timestamp if the event starts on this day; nil otherwise.
    var startMs: Int64? {
        switch self {
        case .range(let start, _), .from(let start): start
        case .allDay, .until: nil
        }
    }
}

nonisolated extension Agenda.Section {
    /// Count of rows preceding `nowMs`.
    func rowsBefore(nowMs: Int64) -> Int {
        rows.prefix { $0.time.startMs.map { $0 <= nowMs } ?? true }.count
    }
}

/// Summary status line shown below today's date.
nonisolated enum AgendaStatus: Equatable, Sendable {
    case startsIn(minutes: Int, title: String)
    case startsAt(Int64, title: String)
    case until(Int64, title: String)
    case nothingElse
    case nothing

    init(of rows: [Agenda.Row], nowMs: Int64) {
        let timed = rows.filter {
            $0.occurrence.allDay == nil && $0.occurrence.treatment != .declined
        }.map(\.occurrence)
        if let next = timed.first(where: { $0.startMs > nowMs }) {
            // Round up to avoid showing "0 minutes".
            let minutes = Int((next.startMs - nowMs + 59_999) / 60_000)
            self = minutes <= 60
                ? .startsIn(minutes: minutes, title: next.displayTitle)
                : .startsAt(next.startMs, title: next.displayTitle)
        } else if let current = timed.last(where: { $0.startMs <= nowMs && nowMs < $0.endMs }) {
            self = .until(current.endMs, title: current.displayTitle)
        } else {
            self = rows.isEmpty ? .nothing : .nothingElse
        }
    }

    func wording(in context: DateContext) -> String {
        switch self {
        case .startsIn(let minutes, let title):
            minutes == 1
                ? String(localized: "\(title) in 1 minute", comment: "Next upcoming event and its start time.")
                : String(localized: "\(title) in \(minutes) minutes", comment: "Next upcoming event and its start time.")
        case .startsAt(let time, let title):
            String(localized: "\(title) at \(context.time(ms: time))", comment: "Next upcoming event and its start time.")
        case .until(let time, let title):
            String(localized: "\(title) until \(context.time(ms: time))", comment: "Current event and its end time.")
        case .nothingElse: String(localized: "Nothing else today")
        case .nothing: String(localized: "Nothing today")
        }
    }
}

nonisolated extension DateContext {
    /// Formats a same-day time interval (e.g., "9:00 – 9:30 AM"), or a single time for zero-duration events.
    func timeRange(startMs: Int64, endMs: Int64) -> String {
        guard endMs > startMs else { return time(ms: startMs) }
        let style = Date.IntervalFormatStyle(
            locale: calendar.locale ?? .current, calendar: calendar, timeZone: calendar.timeZone)
        return (Date(ms: startMs)..<Date(ms: endMs)).formatted(style.hour().minute())
    }
}
