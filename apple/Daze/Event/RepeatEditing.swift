import DazeFFI
import Foundation

nonisolated enum RepeatChoice: Hashable, Sendable {
    case never
    case preset(RepeatPreset)
    /// Uses the custom rule stored in `RepeatState.rule`.
    case custom
    /// Preserves an existing rule that the editor UI cannot represent.
    case keep
}

/// Editable recurrence state shared by event and reminder forms.
nonisolated struct RepeatState: Equatable {
    var choice: RepeatChoice
    var rule: RepeatRuleView
    var end: RepeatEndView

    init(_ saved: RepeatView, start: Day) {
        rule = RepeatPreset.weekly.rule()
        end = .never
        switch saved {
        case .none: choice = .never
        case .custom: choice = .keep
        case .rule(let saved):
            choice = RepeatPreset(matching: saved, start: start).map(RepeatChoice.preset) ?? .custom
            rule = saved.normalized(start: start)
            end = saved.end
        }
    }
}

/// Form model interface consumed by `RepeatFields` for both events and reminders.
protocol RepeatEditing: AnyObject, Observable {
    var repeats: RepeatState { get set }
    /// Anchor date for the recurrence rule.
    var startDay: Day { get }
    var context: DateContext { get }
    /// Previously persisted recurrence, returned unchanged if the user does not edit it.
    var savedRepeat: RepeatView { get }
    var originalRepeat: RepeatState { get }
    var originalStartDay: Day { get }
    var repeatProblem: String? { get }
    /// Unit label for count-based end conditions (e.g., "time"/"times" or "event"/"events").
    func countName(_ count: Int) -> LocalizedStringResource
}

extension RepeatEditing {
    var repeatChoice: RepeatChoice {
        get { repeats.choice }
        set {
            guard newValue != repeats.choice else { return }
            // Seed custom editing with the previously selected preset rule.
            if newValue == .custom, case .preset(let preset) = repeats.choice {
                repeats.rule = preset.rule()
            }
            repeats.choice = newValue
        }
    }

    /// Display description for an uneditable existing rule, falling back to the raw rule text.
    var keptRule: String? {
        guard case .custom(let text, let summary) = savedRepeat else { return nil }
        return RepeatView.isWorded(summary) ? summary : text
    }

    /// Normalized recurrence rule for the current selection, or nil if none or unchanged.
    var rule: RepeatRuleView? {
        var rule: RepeatRuleView
        switch repeats.choice {
        case .never, .keep: return nil
        case .preset(let preset): rule = preset.rule()
        case .custom: rule = repeats.rule
        }
        rule.end = repeats.end
        return rule.normalized(start: startDay)
    }

    var frequency: FrequencyView {
        get { repeats.rule.frequency }
        set { repeats.rule.frequency = newValue }
    }

    var interval: Int {
        get { Int(repeats.rule.interval) }
        set { repeats.rule.interval = UInt32(min(max(newValue, 1), 999)) }
    }

    var monthlyMode: MonthlyModeView {
        get { repeats.rule.monthly }
        set { repeats.rule.monthly = newValue }
    }

    func repeats(on weekday: WeekdayView) -> Bool {
        let chosen = repeats.rule.weekdays
        return chosen.isEmpty ? weekday == WeekdayView(of: startDay) : chosen.contains(weekday)
    }

    /// Toggles a weekday in the weekly rule, keeping at least one weekday selected.
    func setRepeats(_ on: Bool, on weekday: WeekdayView) {
        var chosen = WeekdayView.all.filter(repeats(on:))
        chosen.removeAll { $0 == weekday }
        if on { chosen.append(weekday) }
        guard !chosen.isEmpty else { return }
        // Leave weekdays empty when only the start day's weekday is selected so it tracks date changes.
        chosen = WeekdayView.all.filter(chosen.contains)
        repeats.rule.weekdays = chosen == [WeekdayView(of: startDay)] ? [] : chosen
    }

    var repeatEnd: RepeatEndView {
        get { repeats.end }
        set { repeats.end = newValue }
    }

    /// Default end date suggested when switching to an "until date" end condition.
    var suggestedLastDay: Day {
        let frequency = rule?.frequency ?? .weekly
        let months =
            switch frequency {
            case .daily: 1
            case .weekly: 3
            case .monthly: 12
            case .yearly: 60
            }
        return startDay.adding(months: months)
    }

    /// Whether the repeat rule changed. Moving an event without changing its rule leaves this
    /// false so the engine adjusts the rule according to the edit scope.
    var isRepeatChanged: Bool {
        guard repeats != originalRepeat else { return false }
        switch (repeats.choice, savedRepeat) {
        case (.never, .none), (.keep, .custom): return false
        case (_, .rule(let old)): return rule != old.normalized(start: originalStartDay)
        default: return true
        }
    }

    var repeatView: RepeatView {
        guard isRepeatChanged else { return savedRepeat }
        return rule.map(RepeatView.rule) ?? .none
    }
}
