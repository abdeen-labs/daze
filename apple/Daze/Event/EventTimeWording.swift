import DazeFFI
import Foundation

/// Formatted date, time, and secondary time-zone strings for event detail headers.
nonisolated struct EventTimeWording: Equatable, Sendable {
    /// Full date string (e.g., "Wednesday, January 13") or multi-day range.
    let date: String
    /// Relative day name ("Today", "Tomorrow", "Yesterday") for single-day adjacent events.
    let nearDate: String?
    /// Time range or "All day"; nil when `date` already includes start and end times.
    let time: String?
    /// Secondary time string in the event's original time zone when its offset differs from the device's.
    let elsewhere: String?

    init(_ occurrence: OccurrenceView, time eventTime: EventTimeView?, today: Day, in context: DateContext) {
        let days = occurrence.days(in: context)
        let isThisYear = [days.lowerBound, days.upperBound].allSatisfy {
            $0.components.year == today.components.year
        }
        let isOneDay = days.lowerBound == days.upperBound
        nearDate =
            switch isOneDay ? today.distance(to: days.lowerBound) : nil {
            case 0: String(localized: "Today")
            case 1: String(localized: "Tomorrow")
            case -1: String(localized: "Yesterday")
            default: nil
            }

        if occurrence.allDay != nil {
            var style = isOneDay
                ? context.style.weekday(.wide).month(.wide).day()
                : context.style.weekday(.abbreviated).month(.abbreviated).day()
            if !isThisYear { style = style.year() }
            let (first, last) = (
                context.format(days.lowerBound, style), context.format(days.upperBound, style))
            let count = days.lowerBound.distance(to: days.upperBound) + 1
            date = isOneDay ? first : Self.range(first, last)
            time = isOneDay
                ? String(localized: "All day")
                : String(localized: "All day, \(count) days", comment: "Multi-day all-day event duration.")
            elsewhere = nil
            return
        }

        let start = Date(ms: occurrence.startMs)
        let end = Date(ms: max(occurrence.startMs, occurrence.endMs))
        if isOneDay {
            let style = context.style.weekday(.wide).month(.wide).day()
            date = context.format(days.lowerBound, isThisYear ? style : style.year())
            time = Self.times(from: start, to: end, in: context)
        } else {
            var style = context.style.weekday(.abbreviated).month(.abbreviated).day()
            if !isThisYear { style = style.year() }
            let full = style.hour().minute()
            date = Self.range(start.formatted(full), end.formatted(full))
            time = nil
        }
        elsewhere = Self.elsewhere(eventTime, from: start, to: end, in: context)
    }

    /// Single-line combined date and time (e.g., "Today, 16:00 – 17:00").
    var oneLine: String {
        guard let time else { return date }
        return String(localized: "\(nearDate ?? date), \(time)", comment: "Event date followed by time.")
    }

    private static func times(from start: Date, to end: Date, in context: DateContext) -> String {
        if start == end { return start.formatted(context.style.hour().minute()) }
        // DateIntervalFormatStyle adds dates when the interval crosses midnight; format separately.
        guard context.day(at: start) == context.day(at: end) else {
            let style = context.style.hour().minute()
            return range(start.formatted(style), end.formatted(style))
        }
        return (start..<end).formatted(
            Date.IntervalFormatStyle(
                locale: context.calendar.locale ?? .current, calendar: context.calendar,
                timeZone: context.calendar.timeZone
            ).hour().minute())
    }

    private static func range(_ start: String, _ end: String) -> String {
        String(localized: "\(start) – \(end)", comment: "Date or time range.")
    }

    private static func elsewhere(
        _ time: EventTimeView?, from start: Date, to end: Date, in context: DateContext
    ) -> String? {
        guard case .timed(_, let startZone, _, let endZone) = time else { return nil }
        let device = context.calendar.timeZone
        let first = startZone.flatMap(TimeZone.init(identifier:)) ?? device
        let last = endZone.flatMap(TimeZone.init(identifier:)) ?? device
        // Omit the secondary time line when offsets match the device time zone.
        guard
            first.secondsFromGMT(for: start) != device.secondsFromGMT(for: start)
                || last.secondsFromGMT(for: end) != device.secondsFromGMT(for: end)
        else { return nil }

        let (there, thereAtEnd) = (context.inZone(first), context.inZone(last))
        let otherDate =
            there.day(at: start) != context.day(at: start)
            || thereAtEnd.day(at: end) != context.day(at: end)
        func full(_ date: Date, _ context: DateContext) -> String {
            let style = context.style.hour().minute()
            return date.formatted(
                otherDate ? style.weekday(.abbreviated).month(.abbreviated).day() : style)
        }
        if first.secondsFromGMT(for: end) != last.secondsFromGMT(for: end) {
            return String(
                localized: "\(full(start, there)) in \(ZoneName.city(first)) – \(full(end, thereAtEnd)) in \(ZoneName.city(last))",
                comment: "Start time and city followed by end time and city.")
        }
        let isOneDay = there.day(at: start) == there.day(at: max(start, end - 1))
        let times =
            !otherDate && isOneDay
            ? Self.times(from: start, to: end, in: there)
            : range(
                full(start, there), isOneDay ? end.formatted(there.style.hour().minute()) : full(end, there))
        return String(
            localized: "\(times) in \(ZoneName.city(first))",
            comment: "Event time in its original time zone followed by city name.")
    }
}

/// Formatting helpers for time zone city names and GMT offsets.
nonisolated enum ZoneName {
    /// "New York" for `America/New_York`.
    static func city(_ zone: TimeZone) -> String { city(zone.identifier) }

    static func city(_ identifier: String) -> String {
        let last = identifier.split(separator: "/").last.map(String.init) ?? identifier
        return last.replacing("_", with: " ")
    }

    /// "GMT-5" on that date.
    static func offset(_ zone: TimeZone, at date: Date, locale: Locale) -> String {
        date.formatted(
            Date.FormatStyle(locale: locale, timeZone: zone).timeZone(.localizedGMT(.short)))
    }
}

/// Searchable time zone entry for the zone picker.
nonisolated struct ZoneChoice: Identifiable, Equatable, Sendable {
    let id: String
    let city: String
    /// "Eastern Time".
    let name: String
    let offset: String

    init?(_ identifier: String, at date: Date, locale: Locale) {
        guard let zone = TimeZone(identifier: identifier) else { return nil }
        id = identifier
        city = ZoneName.city(identifier)
        name = zone.localizedName(for: .generic, locale: locale) ?? identifier
        offset = ZoneName.offset(zone, at: date, locale: locale)
    }

    /// All known time zones sorted alphabetically by city.
    static func all(at date: Date, locale: Locale) -> [ZoneChoice] {
        TimeZone.knownTimeZoneIdentifiers
            .compactMap { ZoneChoice($0, at: date, locale: locale) }
            .sorted { $0.city.localizedStandardCompare($1.city) == .orderedAscending }
    }

    /// Filters `zones` by `search`, prioritizing prefix city matches; when empty, puts `device` first.
    static func matching(_ search: String, in zones: [ZoneChoice], device: String) -> [ZoneChoice] {
        guard !search.isEmpty else {
            return zones.filter { $0.id == device } + zones.filter { $0.id != device }
        }
        let found = zones.filter { $0.matches(search) }
        func leads(_ zone: ZoneChoice) -> Bool {
            zone.city.range(
                of: search, options: [.caseInsensitive, .diacriticInsensitive, .anchored]) != nil
        }
        return found.filter(leads) + found.filter { !leads($0) }
    }

    /// True if every whitespace-separated token matches the city, localized name, identifier, or offset.
    func matches(_ search: String) -> Bool {
        let text = [city, name, id, offset].joined(separator: " ")
        return search.split(separator: " ").allSatisfy { text.localizedStandardContains($0) }
    }
}
