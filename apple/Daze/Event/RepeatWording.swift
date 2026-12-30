import DazeFFI
import Foundation

nonisolated extension WeekdayView {
    static let all: [WeekdayView] = [
        .sunday, .monday, .tuesday, .wednesday, .thursday, .friday, .saturday,
    ]

    /// The weekday a date falls on.
    init(of day: Day) {
        self = Self.all[day.weekday - 1]
    }

    /// 0 is Sunday, for `Calendar`'s arrays of names.
    var index: Int { Self.all.firstIndex(of: self)! }

    func name(in context: DateContext) -> String {
        context.calendar.standaloneWeekdaySymbols[index]
    }

    /// Weekdays starting from the user's first day of the week.
    static func ordered(in context: DateContext) -> [WeekdayView] {
        (0..<7).map { all[(context.calendar.firstWeekday - 1 + $0) % 7] }
    }
}

/// The repeat rules the editor offers by name. Each follows the event's start date, so moving
/// the start from Tuesday to Wednesday makes "every week on Tuesday" mean Wednesdays.
nonisolated enum RepeatPreset: CaseIterable, Hashable, Sendable {
    case daily, weekdays, weekly, monthlyOnDay, monthlyOnWeekday, yearly

    func rule(end: RepeatEndView = .never) -> RepeatRuleView {
        let frequency: FrequencyView =
            switch self {
            case .daily: .daily
            case .weekdays, .weekly: .weekly
            case .monthlyOnDay, .monthlyOnWeekday: .monthly
            case .yearly: .yearly
            }
        return RepeatRuleView(
            frequency: frequency, interval: 1,
            weekdays: self == .weekdays ? [.monday, .tuesday, .wednesday, .thursday, .friday] : [],
            monthly: self == .monthlyOnWeekday ? .weekdayOfMonth : .dayOfMonth, end: end)
    }

    /// The preset that means the same as `rule` for an event starting on `start`, whatever
    /// the rule's end.
    init?(matching rule: RepeatRuleView, start: Day) {
        let rule = rule.normalized(start: start)
        guard let match = Self.allCases.first(where: { $0.rule(end: rule.end) == rule }) else {
            return nil
        }
        self = match
    }

    /// The preset's name in the repeat menu.
    func label(start: Day, in context: DateContext) -> String {
        let weekday = WeekdayView(of: start).name(in: context)
        switch self {
        case .daily: return String(localized: "Every Day")
        case .weekdays: return String(localized: "Every Weekday")
        case .weekly: return String(localized: "Every Week on \(weekday)")
        case .monthlyOnDay:
            return String(
                localized: "Every Month on the \(MonthPosition.ordinal(of: start, in: context))",
                comment: "A repeat choice. The variable is a date in the month, such as “29th”.")
        case .monthlyOnWeekday:
            switch MonthPosition(of: start) {
            case .first: return String(localized: "Every Month on the First \(weekday)")
            case .second: return String(localized: "Every Month on the Second \(weekday)")
            case .third: return String(localized: "Every Month on the Third \(weekday)")
            case .fourth: return String(localized: "Every Month on the Fourth \(weekday)")
            case .last: return String(localized: "Every Month on the Last \(weekday)")
            }
        case .yearly: return String(localized: "Every Year")
        }
    }
}

/// Which of its weekday a date is in its month. As in the engine, the last one is always
/// "last", even when it is also the fourth.
nonisolated enum MonthPosition: Sendable {
    case first, second, third, fourth, last

    init(of day: Day) {
        let isLast = (day + 7).components.month != day.components.month
        switch (day.components.day - 1) / 7 {
        case _ where isLast: self = .last
        case 0: self = .first
        case 1: self = .second
        case 2: self = .third
        default: self = .fourth
        }
    }

    /// The date as an ordinal: "29th".
    static func ordinal(of day: Day, in context: DateContext) -> String {
        let formatter = NumberFormatter()
        formatter.numberStyle = .ordinal
        formatter.locale = context.calendar.locale
        let number = day.components.day
        return formatter.string(from: number as NSNumber) ?? "\(number)"
    }
}

nonisolated extension RepeatRuleView {
    /// The rule with everything that has no effect removed, so that rules that mean the same
    /// for this start are equal. No weekdays means the start's own.
    func normalized(start: Day) -> RepeatRuleView {
        var rule = self
        rule.interval = max(1, interval)
        rule.weekdays = WeekdayView.all.filter(weekdays.contains)
        if frequency != .weekly || rule.weekdays == [WeekdayView(of: start)] { rule.weekdays = [] }
        if frequency != .monthly { rule.monthly = .dayOfMonth }
        return rule
    }

    /// The rule as a sentence without its period: "Every 2 weeks on Tuesday and Thursday
    /// until March 3, 2027".
    func summary(start: Day, in context: DateContext) -> String {
        let pattern = pattern(start: start, in: context)
        switch end {
        case .never: return pattern
        case .count(let count):
            return count == 1
                ? String(
                    localized: "\(pattern), 1 time",
                    comment: "A repeat rule that ends after one event.")
                : String(
                    localized: "\(pattern), \(Int(count)) times",
                    comment: "A repeat rule, then how many events it makes.")
        case .until(let date):
            let last = context.format(Day(date), context.style.month(.wide).day().year())
            return String(
                localized: "\(pattern) until \(last)",
                comment: "A repeat rule, then the last date it applies to.")
        }
    }

    private func pattern(start: Day, in context: DateContext) -> String {
        let rule = normalized(start: start)
        let count = Int(rule.interval)
        switch rule.frequency {
        case .daily:
            return count == 1
                ? String(localized: "Every day") : String(localized: "Every \(count) days")
        case .weekly:
            if RepeatPreset(matching: rule, start: start) == .weekdays {
                return String(localized: "Every weekday")
            }
            let chosen = rule.weekdays.isEmpty ? [WeekdayView(of: start)] : rule.weekdays
            let names = WeekdayView.ordered(in: context).filter(chosen.contains)
                .map { $0.name(in: context) }
                .formatted(.list(type: .and).locale(context.calendar.locale ?? .current))
            return count == 1
                ? String(localized: "Every week on \(names)")
                : String(localized: "Every \(count) weeks on \(names)")
        case .monthly:
            let day = rule.monthly.description(start: start, in: context)
            return count == 1
                ? String(
                    localized: "Every month \(day)",
                    comment: "The variable is “on the 29th” or “on the last Tuesday”.")
                : String(
                    localized: "Every \(count) months \(day)",
                    comment: "The second variable is “on the 29th” or “on the last Tuesday”.")
        case .yearly:
            let date = context.format(start, context.style.month(.wide).day())
            return count == 1
                ? String(localized: "Every year on \(date)")
                : String(localized: "Every \(count) years on \(date)")
        }
    }
}

nonisolated extension MonthlyModeView {
    /// "on the 29th" or "on the last Tuesday".
    func description(start: Day, in context: DateContext) -> String {
        if self == .dayOfMonth {
            return String(localized: "on the \(MonthPosition.ordinal(of: start, in: context))")
        }
        let weekday = WeekdayView(of: start).name(in: context)
        return switch MonthPosition(of: start) {
        case .first: String(localized: "on the first \(weekday)")
        case .second: String(localized: "on the second \(weekday)")
        case .third: String(localized: "on the third \(weekday)")
        case .fourth: String(localized: "on the fourth \(weekday)")
        case .last: String(localized: "on the last \(weekday)")
        }
    }

    /// The same as a choice of its own in a menu: "The 29th" or "The Last Tuesday".
    func label(start: Day, in context: DateContext) -> String {
        if self == .dayOfMonth {
            return String(localized: "The \(MonthPosition.ordinal(of: start, in: context))")
        }
        let weekday = WeekdayView(of: start).name(in: context)
        return switch MonthPosition(of: start) {
        case .first: String(localized: "The First \(weekday)")
        case .second: String(localized: "The Second \(weekday)")
        case .third: String(localized: "The Third \(weekday)")
        case .fourth: String(localized: "The Fourth \(weekday)")
        case .last: String(localized: "The Last \(weekday)")
        }
    }
}

nonisolated extension RepeatView {
    /// Whether the engine could put a custom rule in words. For the rare rule that it can't, the
    /// summary is only "Custom".
    static func isWorded(_ summary: String) -> Bool { summary != "Custom" }
}
