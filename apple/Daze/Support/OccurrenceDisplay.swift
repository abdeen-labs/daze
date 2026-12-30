import DazeFFI
import Foundation

/// How an occurrence is drawn, beyond its color. Every case looks different without
/// relying on color.
nonisolated enum EventTreatment: Equatable, Sendable {
    /// Solid fill or a filled dot.
    case normal
    /// Diagonal stripes or a half-filled dot: tentative, or an invitation not yet answered.
    case tentative
    /// Struck through, outlined and quiet: declined or cancelled.
    case declined
    /// Outlined, with a hollow dot: it doesn't block time.
    case free
}

nonisolated extension OccurrenceView {
    var treatment: EventTreatment {
        if status == .cancelled || rsvp == .declined { return .declined }
        if status == .tentative || rsvp == .tentative || rsvp == .needsAction { return .tentative }
        return isFree ? .free : .normal
    }

    var displayTitle: String {
        title.isEmpty
            ? String(localized: "Untitled", comment: "Shown for an event that has no title.")
            : title
    }

    /// The first and last dates this occurrence touches, both inclusive. An event that ends
    /// exactly at midnight doesn't touch the next day.
    func days(in context: DateContext) -> ClosedRange<Day> {
        if let allDay {
            let start = Day(allDay.start)
            return start...max(start, Day(allDay.end) - 1)
        }
        let start = context.day(atMs: startMs)
        return start...max(start, context.day(atMs: max(startMs, endMs - 1)))
    }

    /// When this occurrence happens, in words that follow the locale: "9:00 – 9:30 AM",
    /// "Jan 5 – 7", or "Jan 5, 2027" for an all-day event.
    func timeDescription(in context: DateContext) -> String {
        let days = days(in: context)
        let interval = Date.IntervalFormatStyle(
            locale: context.calendar.locale ?? .current, calendar: context.calendar,
            timeZone: context.calendar.timeZone)
        if allDay != nil {
            if days.lowerBound == days.upperBound {
                return context.format(
                    days.lowerBound, context.style.weekday(.wide).month(.wide).day())
            }
            // Noon on each side keeps an interval from collapsing or spilling over.
            let range =
                context.date(on: days.lowerBound, hour: 12)..<context.date(
                    on: days.upperBound, hour: 12)
            return range.formatted(interval.month(.abbreviated).day())
        }
        let range = Date(ms: startMs)..<Date(ms: max(startMs, endMs))
        return days.lowerBound == days.upperBound
            ? range.formatted(interval.hour().minute())
            : range.formatted(interval.month(.abbreviated).day().hour().minute())
    }

    /// Everything the chip shows visually, in words, for VoiceOver.
    func accessibilityDescription(calendarName: String?, in context: DateContext) -> String {
        var parts = [displayTitle]
        if allDay != nil {
            parts.append(String(localized: "All day"))
        }
        parts.append(timeDescription(in: context))
        if let location, !location.isEmpty { parts.append(location) }
        switch treatment {
        case .normal: break
        case .tentative:
            parts.append(
                rsvp == .needsAction
                    ? String(localized: "Not answered") : String(localized: "Tentative"))
        case .declined:
            parts.append(
                status == .cancelled
                    ? String(localized: "Cancelled") : String(localized: "Declined"))
        case .free: parts.append(String(localized: "Free"))
        }
        if isRecurring { parts.append(String(localized: "Repeats")) }
        if let calendarName {
            parts.append(
                String(localized: "\(calendarName) calendar", comment: "Which calendar an event is in, read by VoiceOver."))
        }
        return parts.joined(separator: ", ")
    }
}
