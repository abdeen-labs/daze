import DazeFFI
import Foundation

/// Formats titles, relative start times, and body text for event notifications.
nonisolated enum AlertWording {
    /// Start timing of an alerted event.
    enum Start: Equatable, Sendable {
        case timed(ms: Int64)
        case allDay(Day)
    }

    static func title(_ alert: AlertView) -> String { title(alert.title) }

    static func title(_ title: String) -> String {
        title.isEmpty
            ? String(localized: "Untitled", comment: "Shown for an event that has no title.")
            : title
    }

    static func body(_ alert: AlertView, nowMs: Int64, in context: DateContext) -> String {
        body(alert.start, location: alert.location, nowMs: nowMs, in: context)
    }

    static func body(
        _ start: Start, location: String?, nowMs: Int64, in context: DateContext
    ) -> String {
        var lines = [when(start, nowMs: nowMs, in: context)]
        if let location, !location.isEmpty { lines.append(location) }
        return lines.joined(separator: "\n")
    }

    static func when(_ alert: AlertView, nowMs: Int64, in context: DateContext) -> String {
        when(alert.start, nowMs: nowMs, in: context)
    }

    private static func when(_ start: Start, nowMs: Int64, in context: DateContext) -> String {
        let today = context.day(atMs: nowMs)
        let startMs: Int64
        switch start {
        case .allDay(let day): return allDayText(starting: day, today: today, in: context)
        case .timed(let ms): startMs = ms
        }
        let time = context.time(ms: startMs)
        let day = context.day(atMs: startMs)
        // Round to the nearest minute because delivery may lag slightly behind the scheduled instant.
        let minutes = Int((Double(startMs - nowMs) / 60_000).rounded())
        switch minutes {
        case 0:
            return String(localized: "Now, at \(time)", comment: "An event starts now.")
        case 1..<60:
            return String(
                localized: "In \(duration(minutes)), at \(time)",
                comment: "When an event starts: In 10 minutes, at 9:00 AM")
        case 60... where day == today:
            return minutes.isMultiple(of: 60)
                ? String(
                    localized: "In \(duration(minutes)), at \(time)",
                    comment: "When an event starts: In 10 minutes, at 9:00 AM")
                : String(localized: "Today at \(time)")
        case 60...:
            if day == today + 1 { return String(localized: "Tomorrow at \(time)") }
            return String(
                localized: "\(name(of: day, today: today, in: context)) at \(time)",
                comment: "A day and a time: Friday at 9:00 AM")
        case -59 ... -1:
            return String(
                localized: "Started \(duration(-minutes)) ago, at \(time)",
                comment: "Started 5 minutes ago, at 9:00 AM")
        default:
            if day == today { return String(localized: "Started at \(time)") }
            if day == today - 1 { return String(localized: "Started yesterday at \(time)") }
            return String(
                localized: "Started \(name(of: day, today: today, in: context)) at \(time)",
                comment: "A day and a time: Started January 5 at 9:00 AM")
        }
    }

    private static func allDayText(starting day: Day, today: Day, in context: DateContext) -> String {
        if day <= today { return String(localized: "Today, all day") }
        if day == today + 1 { return String(localized: "Tomorrow, all day") }
        return String(
            localized: "\(name(of: day, today: today, in: context)), all day",
            comment: "A day: Friday, all day")
    }

    /// Returns the weekday name within the next 7 days, or the month and day otherwise.
    private static func name(of day: Day, today: Day, in context: DateContext) -> String {
        (today..<today + 7).contains(day)
            ? context.format(day, context.style.weekday(.wide))
            : context.format(day, context.style.month(.wide).day())
    }

    private static func duration(_ minutes: Int) -> String {
        let format = Duration.UnitsFormatStyle(allowedUnits: [.hours, .minutes], width: .wide)
        return Duration.seconds(minutes * 60).formatted(format)
    }
}

nonisolated extension AlertView {
    fileprivate var start: AlertWording.Start {
        allDay.map { .allDay(Day($0.start)) } ?? .timed(ms: startMs)
    }
}
