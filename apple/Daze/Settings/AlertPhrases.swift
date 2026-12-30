import DazeFFI
import Foundation

/// Alerts, lengths and times of day in words that follow the locale.
nonisolated struct AlertPhrases: Sendable {
    let locale: Locale

    /// Lengths and times of day depend on the locale alone.
    var context: DateContext {
        DateContext(timeZone: .gmt, locale: locale, firstWeekday: 1)
    }

    /// “1 hour, 30 minutes”.
    func length(minutes: Int) -> String {
        Duration.seconds(minutes * 60).formatted(
            .units(allowed: [.weeks, .days, .hours, .minutes], width: .wide).locale(locale))
    }

    /// Minutes after midnight as a clock time. 1440 is midnight at the end of the day.
    func time(minuteOfDay: Int) -> String {
        context.timeOfDay(minute: minuteOfDay)
    }

    /// The event editor's words, as they read inside a sentence: “10 minutes before”,
    /// “at the start”, or “1 day before at 9:00 AM”.
    func alert(_ spec: AlertSpecView) -> String {
        switch spec {
        case .before(0):
            String(localized: "at the start", comment: "When an alert comes, inside a sentence.")
        case .onDay(0, let minute):
            String(
                localized: "on the day at \(time(minuteOfDay: Int(minute)))",
                comment: "When an alert comes, inside a sentence. The variable is a time of day.")
        default:
            spec.description(isAllDay: false, in: context)
        }
    }

    /// Several alerts: “10 minutes and 5 minutes before”.
    func alerts(_ specs: [AlertSpecView]) -> String {
        let lengths = specs.compactMap { spec -> String? in
            guard case .before(let minutes) = spec, minutes > 0 else { return nil }
            return length(minutes: Int(minutes))
        }
        if specs.count > 1, lengths.count == specs.count {
            return String(
                localized: "\(list(lengths)) before",
                comment: "When an alert comes. The variable is a length of time.")
        }
        return list(specs.map(alert))
    }

    func list(_ items: [String]) -> String {
        items.formatted(.list(type: .and).locale(locale))
    }

    func alternatives(_ items: [String]) -> String {
        items.formatted(.list(type: .or).locale(locale))
    }
}
