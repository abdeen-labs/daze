import DazeFFI
import Foundation

/// Visual treatment for an occurrence beyond its calendar color.
nonisolated enum EventTreatment: Equatable, Sendable {
    /// Solid fill or a filled dot.
    case normal
    /// Diagonal stripes or a half-filled dot: tentative or awaiting response.
    case tentative
    /// Struck through, outlined, and muted: declined or canceled.
    case declined
    /// Outlined with a hollow dot: does not block time.
    case free
}

nonisolated extension OccurrenceView {
    /// Whether the event has guests or is an invitation. An invitation can hide its guest list.
    var canCopyWithoutGuests: Bool { canEdit && (hasGuests || rsvp != nil) }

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

    /// Localized time range: "9:00 – 9:30 AM", "Jan 5 – 7", or "Jan 5, 2027" for all-day events.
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

    /// VoiceOver summary of the event chip.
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
                    ? String(localized: "No response") : String(localized: "Tentative"))
        case .declined:
            parts.append(
                status == .cancelled
                    ? String(localized: "Canceled") : String(localized: "Declined"))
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
