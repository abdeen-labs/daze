import DazeFFI
import Foundation

nonisolated enum RepeatChoice: Hashable, Sendable {
    case never
    case preset(RepeatPreset)
    /// The rule in `RepeatState.rule`.
    case custom
    /// The saved rule, which the form can't show.
    case keep
}

/// What the repeat fields of a form hold.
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

/// A form that `RepeatFields` can edit: the one for events and the one for reminders.
protocol RepeatEditing: AnyObject, Observable {
    var repeats: RepeatState { get set }
    /// The date the rule starts from.
    var startDay: Day { get }
    var context: DateContext { get }
    /// What was saved before, which an untouched rule is returned as.
    var savedRepeat: RepeatView { get }
    var originalRepeat: RepeatState { get }
    var originalStartDay: Day { get }
    var repeatProblem: String? { get }
    /// What a repeat that ends after a number of times counts.
    func countName(_ count: Int) -> LocalizedStringResource
}

extension RepeatEditing {
    var repeatChoice: RepeatChoice {
        get { repeats.choice }
        set {
            guard newValue != repeats.choice else { return }
            // Custom starts from whatever was chosen before it.
            if newValue == .custom, case .preset(let preset) = repeats.choice {
                repeats.rule = preset.rule()
            }
            repeats.choice = newValue
        }
    }

    /// It came with a rule the form can't show. This says it in words, or gives the
    /// rule itself when there are none.
    var keptRule: String? {
        guard case .custom(let text, let summary) = savedRepeat else { return nil }
        return RepeatView.isWorded(summary) ? summary : text
    }

    /// The rule as chosen, or nil when there is none or it is kept as it is.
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

    /// Adds or removes a weekday. The last one stays, because a weekly rule needs one.
    func setRepeats(_ on: Bool, on weekday: WeekdayView) {
        var chosen = WeekdayView.all.filter(repeats(on:))
        chosen.removeAll { $0 == weekday }
        if on { chosen.append(weekday) }
        guard !chosen.isEmpty else { return }
        // Only the start's own weekday is stored as none, so that it follows the start.
        chosen = WeekdayView.all.filter(chosen.contains)
        repeats.rule.weekdays = chosen == [WeekdayView(of: startDay)] ? [] : chosen
    }

    var repeatEnd: RepeatEndView {
        get { repeats.end }
        set { repeats.end = newValue }
    }

    /// A last date to suggest: a sensible number of repeats from the start.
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
