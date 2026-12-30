import DazeFFI
import Foundation

nonisolated extension AlertSpecView {
    /// The engine's limit.
    static let maxDaysBefore = 28
    /// Default alert time for all-day events (9:00 AM).
    static let defaultMinuteOfDay: UInt32 = 9 * 60

    /// The same alert as a time of day some days before. Minutes before an all-day event
    /// count back from its midnight.
    var onDayForm: (daysBefore: Int, minuteOfDay: Int) {
        switch self {
        case .onDay(let days, let minute): return (Int(days), Int(minute))
        case .before(let minutes):
            let days = (Int(minutes) + 1439) / 1440
            return (days, days * 1440 - Int(minutes))
        }
    }

    /// The nearest alert that makes sense after an event becomes all-day or stops being so.
    /// The time of day can't be carried over, because the event had no such time before.
    func converted(toAllDay: Bool) -> AlertSpecView {
        switch (self, toAllDay) {
        case (.before(let minutes), true):
            .onDay(daysBefore: minutes / 1440, minuteOfDay: Self.defaultMinuteOfDay)
        case (.onDay(let days, _), false):
            .before(minutes: days * 1440)
        default: self
        }
    }

    /// The alert in words, such as "1 hour before" or "1 day before at 9:00 AM".
    func description(isAllDay: Bool, in context: DateContext) -> String {
        if case .before(let minutes) = self, !isAllDay {
            return Self.before(minutes: Int(minutes), in: context)
        }
        let (days, minute) = onDayForm
        let time = context.timeOfDay(minute: minute)
        if days == 0 {
            return String(localized: "On the day at \(time)", comment: "When an alert goes off.")
        }
        return String(
            localized: "\(Self.span(minutes: days * 1440, in: context)) before at \(time)",
            comment: "When an alert goes off: a number of days, then a time of day.")
    }

    static func before(minutes: Int, in context: DateContext) -> String {
        if minutes == 0 {
            return String(localized: "At the start", comment: "An alert at an event’s start time.")
        }
        return String(
            localized: "\(span(minutes: minutes, in: context)) before",
            comment: "When an alert goes off: a length of time before the event.")
    }

    static func daysBefore(_ days: Int, in context: DateContext) -> String {
        days == 0
            ? String(localized: "On the day", comment: "An alert on the day of an all-day event.")
            : before(minutes: days * 1440, in: context)
    }

    /// "10 min", for a pill.
    static func length(minutes: Int, in context: DateContext) -> String {
        Duration.seconds(minutes * 60).formatted(
            .units(allowed: [.days, .hours, .minutes], width: .abbreviated)
                .locale(context.calendar.locale ?? .current))
    }

    private static func span(minutes: Int, in context: DateContext) -> String {
        // Weeks only when they come out even: "10 days", not "1 week, 3 days".
        let units: Set<Duration.UnitsFormatStyle.Unit> =
            minutes % (7 * 1440) == 0 ? [.weeks] : [.days, .hours, .minutes]
        return Duration.seconds(minutes * 60).formatted(
            .units(allowed: units, width: .wide)
                .locale(context.calendar.locale ?? .current))
    }
}
