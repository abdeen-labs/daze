import DazeFFI
import Foundation

/// The kinds of condition a rule can have.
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
        case .allDay: "All-Day or Timed"
        case .location: "Location"
        case .guests: "Guests"
        case .videoLink: "Video Link"
        case .reply: "Your Reply"
        case .eventType: "Event Type"
        case .title: "Title"
        case .length: "Length"
        case .timeOfDay: "Time of Day"
        }
    }

    /// How many conditions of this kind make sense together: a title can have to contain two
    /// words, and a length can have a lower and an upper bound.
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

/// The rule being created or changed in the rule editor.
@Observable
final class RuleEditorModel: Identifiable {
    struct ConditionRow: Identifiable, Equatable {
        let id: Int
        var condition: ConditionView
        /// The unit a length is being entered in.
        fileprivate(set) var unit: TimeUnit = .minutes
    }

    /// What keeps the rule from being saved.
    enum Problem: Equatable {
        case noCalendars, noReply, noEventType, noTitleText, emptyTimeSpan, noAlerts

        var message: LocalizedStringResource {
            switch self {
            case .noCalendars: "Choose at least one calendar."
            case .noReply: "Choose at least one reply."
            case .noEventType: "Choose at least one event type."
            case .noTitleText: "Enter the text to look for in the title."
            case .emptyTimeSpan: "Choose a start time and an end time that are different."
            case .noAlerts: "Add at least one alert, or replace the default alerts instead."
            }
        }
    }

    let isNew: Bool
    var name: String
    var enabled: Bool
    var action: RuleActionView
    var alerts: [AlertSpecView]
    /// Nil covers every calendar.
    private(set) var calendarIDs: [String]?
    private(set) var conditions: [ConditionRow] = []
    private(set) var isSaving = false
    /// Why saving failed.
    private(set) var failure: UserNotice?

    @ObservationIgnored private let ruleID: String
    /// The choice to come back to after “All calendars” was picked for a moment.
    @ObservationIgnored private var lastCalendarIDs: [String]
    @ObservationIgnored private let engine: EngineClient
    @ObservationIgnored private var nextRow = 0

    /// Edits `rule`, or starts a new one when it is nil.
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

    /// The rule as it will be saved.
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

    /// Calendars the rule names that no longer exist.
    func missingCalendars(among calendars: [CalendarView]) -> [String] {
        RuleWording.missingCalendars(calendarIDs ?? [], among: Set(calendars.map(\.id)))
    }

    func forgetMissingCalendars(among calendars: [CalendarView]) {
        let missing = Set(missingCalendars(among: calendars))
        calendarIDs?.removeAll { missing.contains($0) }
    }

    // MARK: Conditions

    /// The kinds that can still be added.
    var kindsToAdd: [ConditionKind] {
        ConditionKind.allCases.filter { kind in
            conditions.count { ConditionKind($0.condition) == kind } < kind.most
        }
    }

    func addCondition(_ kind: ConditionKind) {
        var condition = kind.initial
        // A second length is the other bound.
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

    /// Changes the unit of a length and keeps the number in front of it.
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

    /// Saves the rule. Returns whether the editor is done.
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
