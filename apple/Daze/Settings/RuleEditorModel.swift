import DazeFFI
import Foundation

/// Supported condition types for an alert rule.
nonisolated enum ConditionKind: CaseIterable, Hashable, Sendable {
    case allDay, location, guests, videoLink, reply, eventType, title, length, timeOfDay

    init(_ condition: ConditionView) {
        self =
            switch condition {
            case .allDay: .allDay
            case .hasGuests: .guests
            case .hasLocation: .location
            case .hasVideoLink: .videoLink
            case .rsvp: .reply
            case .eventType: .eventType
            case .titleContains: .title
            case .duration: .length
            case .timeOfDay: .timeOfDay
            }
    }

    var name: LocalizedStringResource {
        switch self {
        case .allDay: "All-day or timed"
        case .location: "Location"
        case .guests: "Guests"
        case .videoLink: "Video link"
        case .reply: "Your reply"
        case .eventType: "Event type"
        case .title: "Title"
        case .length: "Length"
        case .timeOfDay: "Time of day"
        }
    }

    /// Maximum number of conditions of this kind allowed per rule (e.g., multiple title terms,
    /// or lower and upper duration bounds).
    var most: Int {
        switch self {
        case .title: .max
        case .length: 2
        default: 1
        }
    }

    var initial: ConditionView {
        switch self {
        case .allDay: .allDay(value: true)
        case .location: .hasLocation(value: true)
        case .guests: .hasGuests(value: true)
        case .videoLink: .hasVideoLink(value: true)
        case .reply: .rsvp(statuses: [.accepted])
        case .eventType: .eventType(types: [.default])
        case .title: .titleContains(text: "")
        case .length: .duration(comparison: .atLeast, minutes: 60)
        case .timeOfDay: .timeOfDay(fromMinute: 9 * 60, toMinute: 17 * 60)
        }
    }
}

/// Draft state for creating or editing an alert rule.
@Observable
final class RuleEditorModel: Identifiable {
    struct ConditionRow: Identifiable, Equatable {
        let id: Int
        var condition: ConditionView
        /// Display unit for a duration condition.
        fileprivate(set) var unit: TimeUnit = .minutes
    }

    /// Validation errors preventing the rule from being saved.
    enum Problem: Equatable {
        case noCalendars, noReply, noEventType, noTitleText, emptyTimeSpan, noAlerts

        var message: LocalizedStringResource {
            switch self {
            case .noCalendars: "Choose at least one calendar."
            case .noReply: "Choose at least one reply."
            case .noEventType: "Choose at least one event type."
            case .noTitleText: "Enter title text to match."
            case .emptyTimeSpan: "Start and end times must be different."
            case .noAlerts: "Add at least one alert, or replace the default alerts."
            }
        }
    }

    let isNew: Bool
    var name: String
    var enabled: Bool
    var action: RuleActionView
    var alerts: [AlertSpecView]
    /// Nil means all calendars.
    private(set) var calendarIDs: [String]?
    private(set) var conditions: [ConditionRow] = []
    private(set) var isSaving = false
    /// Error from the last save attempt.
    private(set) var failure: UserNotice?

    @ObservationIgnored private let ruleID: String
    /// Restored when toggling “All calendars” back off.
    @ObservationIgnored private var lastCalendarIDs: [String]
    @ObservationIgnored private let engine: EngineClient
    @ObservationIgnored private var nextRow = 0

    /// Initializes an editor for `rule`, or a new rule when `rule` is nil.
    init(_ rule: AlertRuleView?, engine: EngineClient) {
        self.engine = engine
        isNew = rule == nil
        ruleID = rule?.id ?? ""
        name = rule?.name ?? ""
        enabled = rule?.enabled ?? true
        action = rule?.action ?? .add
        alerts = rule?.alerts ?? [.before(minutes: 30)]
        calendarIDs = rule?.calendarIds
        lastCalendarIDs = rule?.calendarIds ?? []
        for condition in rule?.conditions ?? [] { append(condition) }
    }

    /// Normalized rule ready to persist.
    var rule: AlertRuleView {
        AlertRuleView(
            id: ruleID, name: name.trimmingCharacters(in: .whitespacesAndNewlines), enabled: enabled,
            calendarIds: calendarIDs, conditions: conditions.map { Self.tidied($0.condition) },
            action: action, alerts: alerts)
    }

    private static func tidied(_ condition: ConditionView) -> ConditionView {
        guard case .titleContains(let text) = condition else { return condition }
        return .titleContains(text: text.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    var problem: Problem? {
        if calendarIDs?.isEmpty == true { return .noCalendars }
        for condition in rule.conditions {
            switch condition {
            case .rsvp(let statuses) where statuses.isEmpty: return .noReply
            case .eventType(let types) where types.isEmpty: return .noEventType
            case .titleContains(let text) where text.isEmpty: return .noTitleText
            case .timeOfDay(let from, let to) where from == to: return .emptyTimeSpan
            default: break
            }
        }
        return action == .add && alerts.isEmpty ? .noAlerts : nil
    }

    // MARK: Calendars

    var coversAllCalendars: Bool {
        get { calendarIDs == nil }
        set {
            guard newValue != (calendarIDs == nil) else { return }
            if newValue {
                lastCalendarIDs = calendarIDs ?? []
                calendarIDs = nil
            } else {
                calendarIDs = lastCalendarIDs
            }
        }
    }

    func covers(_ calendarID: String) -> Bool {
        calendarIDs?.contains(calendarID) ?? true
    }

    func setCovers(_ covered: Bool, calendarID: String) {
        guard var ids = calendarIDs, covered != ids.contains(calendarID) else { return }
        if covered { ids.append(calendarID) } else { ids.removeAll { $0 == calendarID } }
        calendarIDs = ids
    }

    /// Calendar IDs referenced by the rule that no longer exist.
    func missingCalendars(among calendars: [CalendarView]) -> [String] {
        RuleWording.missingCalendars(calendarIDs ?? [], among: Set(calendars.map(\.id)))
    }

    func forgetMissingCalendars(among calendars: [CalendarView]) {
        let missing = Set(missingCalendars(among: calendars))
        calendarIDs?.removeAll { missing.contains($0) }
    }

    // MARK: Conditions

    /// Condition kinds that haven't reached their per-rule limit.
    var kindsToAdd: [ConditionKind] {
        ConditionKind.allCases.filter { kind in
            conditions.count { ConditionKind($0.condition) == kind } < kind.most
        }
    }

    func addCondition(_ kind: ConditionKind) {
        var condition = kind.initial
        // Default a second duration condition to the opposite bound.
        if kind == .length,
            conditions.contains(where: {
                if case .duration(.atLeast, _) = $0.condition { true } else { false }
            })
        {
            condition = .duration(comparison: .atMost, minutes: 120)
        }
        append(condition)
    }

    func removeCondition(_ id: Int) {
        conditions.removeAll { $0.id == id }
    }

    func setCondition(_ condition: ConditionView, of id: Int) {
        guard let index = conditions.firstIndex(where: { $0.id == id }) else { return }
        conditions[index].condition = condition
    }

    /// Updates the duration unit while preserving the numeric quantity.
    func setLengthUnit(_ unit: TimeUnit, of id: Int) {
        guard let index = conditions.firstIndex(where: { $0.id == id }),
            case .duration(let comparison, let minutes) = conditions[index].condition
        else { return }
        let amount = max(Int(minutes) / conditions[index].unit.minutes, 1)
        conditions[index].unit = unit
        conditions[index].condition = .duration(
            comparison: comparison, minutes: UInt32(amount * unit.minutes))
    }

    private func append(_ condition: ConditionView) {
        var row = ConditionRow(id: nextRow, condition: condition)
        if case .duration(_, let minutes) = condition { row.unit = .natural(for: Int(minutes)) }
        conditions.append(row)
        nextRow += 1
    }

    // MARK: Saving

    /// Persists the rule; returns `true` on success.
    func save() async -> Bool {
        guard problem == nil, !isSaving else { return false }
        isSaving = true
        defer { isSaving = false }
        failure = nil
        let rule = rule
        do {
            _ = try await engine.run { try $0.saveAlertRule(rule: rule) }
            return true
        } catch {
            failure = UserNotice(error, during: .changeAlerts)
            return false
        }
    }
}
