import DazeFFI
import Foundation

nonisolated extension RsvpView {
    static let choices: [RsvpView] = [.accepted, .tentative, .declined, .needsAction]

    var name: String {
        switch self {
        case .accepted: String(localized: "Going")
        case .tentative: String(localized: "Maybe")
        case .declined: String(localized: "Not going")
        case .needsAction: String(localized: "Not answered")
        }
    }
}

nonisolated extension EventTypeView {
    static let choices: [EventTypeView] = [
        .default, .focusTime, .outOfOffice, .workingLocation, .birthday, .fromGmail,
    ]

    var name: String {
        switch self {
        case .default: String(localized: "Regular event")
        case .focusTime: String(localized: "Focus time")
        case .outOfOffice: String(localized: "Out of office")
        case .workingLocation: String(localized: "Working location")
        case .birthday: String(localized: "Birthday")
        case .fromGmail: String(localized: "From Gmail")
        }
    }
}

/// Alert rules in sentences: “Events with a location: also alert 2 hours before”.
nonisolated struct RuleWording: Sendable {
    let alerts: AlertPhrases
    /// The names of the calendars that exist, by ID.
    let calendarNames: [String: String]

    init(locale: Locale, calendars: [CalendarView]) {
        alerts = AlertPhrases(locale: locale)
        calendarNames = Dictionary(
            calendars.map { ($0.id, $0.name) }, uniquingKeysWith: { first, _ in first })
    }

    func summary(of rule: AlertRuleView) -> String {
        String(
            localized: "\(events(of: rule)): \(outcome(of: rule))",
            comment: "An alert rule in one sentence. The first variable is the events it covers, such as “Events with a location”, the second what it does, such as “also alert 2 hours before”.")
    }

    // MARK: Which events

    private func events(of rule: AlertRuleView) -> String {
        let events = events(matching: rule.conditions)
        guard let ids = rule.calendarIds else { return events }
        guard !ids.isEmpty else {
            return String(localized: "\(events), in no calendar", comment: "The variable is events, such as “Events with guests”.")
        }
        return String(
            localized: "\(events), in \(alerts.alternatives(names(of: ids)))",
            comment: "The first variable is events, such as “Events with guests”, the second a list of calendar names.")
    }

    /// Names in the rule's order. Calendars that are gone come last, as one item.
    private func names(of ids: [String]) -> [String] {
        let missing = Self.missingCalendars(ids, among: Set(calendarNames.keys)).count
        let known = ids.compactMap { calendarNames[$0] }
        return switch missing {
        case 0: known
        case 1: known + [String(localized: "a deleted calendar")]
        default: known + [String(localized: "\(missing) deleted calendars")]
        }
    }

    static func missingCalendars(_ ids: [String], among known: Set<String>) -> [String] {
        ids.filter { !known.contains($0) }
    }

    private func events(matching conditions: [ConditionView]) -> String {
        // The first all-day condition reads best as an adjective.
        var rest = conditions
        var allDay: Bool?
        let adjective = rest.firstIndex { if case .allDay = $0 { true } else { false } }
        if let adjective, case .allDay(let value) = rest.remove(at: adjective) { allDay = value }
        let traits = rest.map(trait)
        guard !traits.isEmpty else {
            return switch allDay {
            case nil: String(localized: "All events")
            case true?: String(localized: "All-day events")
            case false?: String(localized: "Timed events")
            }
        }
        let list = alerts.list(traits)
        return switch allDay {
        case nil: String(localized: "Events with \(list)", comment: "The variable is a list, such as “a location and guests”.")
        case true?: String(localized: "All-day events with \(list)", comment: "The variable is a list, such as “a location and guests”.")
        case false?: String(localized: "Timed events with \(list)", comment: "The variable is a list, such as “a location and guests”.")
        }
    }

    /// A condition as something an event has, to follow “events with”.
    func trait(_ condition: ConditionView) -> String {
        switch condition {
        case .allDay(let value):
            return value ? String(localized: "whole days") : String(localized: "a start time")
        case .hasGuests(let value):
            return value ? String(localized: "guests") : String(localized: "no guests")
        case .hasLocation(let value):
            return value ? String(localized: "a location") : String(localized: "no location")
        case .hasVideoLink(let value):
            return value ? String(localized: "a video link") : String(localized: "no video link")
        case .rsvp(let statuses):
            guard !statuses.isEmpty else { return String(localized: "a reply you haven’t chosen") }
            return String(
                localized: "the reply \(quoted(statuses.map(\.name)))",
                comment: "The variable is a list of replies, such as “Going” or “Maybe”.")
        case .eventType(let types):
            guard !types.isEmpty else { return String(localized: "a type you haven’t chosen") }
            return String(
                localized: "the type \(quoted(types.map(\.name)))",
                comment: "The variable is a list of event types, such as “Focus time” or “Birthday”.")
        case .titleContains(let text):
            let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !text.isEmpty else { return String(localized: "title text you haven’t entered") }
            return String(
                localized: "“\(text)” in the title",
                comment: "The variable is text the event's title must contain.")
        case .duration(let comparison, let minutes):
            let length = alerts.length(minutes: Int(minutes))
            return switch comparison {
            case .atLeast: String(localized: "a length of at least \(length)")
            case .atMost: String(localized: "a length of at most \(length)")
            }
        case .timeOfDay(let from, let to):
            return String(
                localized: "a start between \(alerts.time(minuteOfDay: Int(from))) and \(alerts.time(minuteOfDay: Int(to)))",
                comment: "Both variables are times of day.")
        }
    }

    private func quoted(_ names: [String]) -> String {
        alerts.alternatives(
            names.map { String(localized: "“\($0)”", comment: "A name in quotation marks.") })
    }

    // MARK: What happens

    private func outcome(of rule: AlertRuleView) -> String {
        switch (rule.action, rule.alerts.isEmpty) {
        case (.add, true): String(localized: "no extra alerts")
        case (.add, false): String(localized: "also alert \(alerts.alerts(rule.alerts))", comment: "The variable is when, such as “2 hours before”.")
        case (.replace, true): String(localized: "no alerts")
        case (.replace, false): String(localized: "only alert \(alerts.alerts(rule.alerts))", comment: "The variable is when, such as “2 hours before”.")
        }
    }
}
