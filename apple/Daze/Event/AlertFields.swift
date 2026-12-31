import DazeFFI
import SwiftUI

/// Editor controls for event alerts (calendar default, none, presets, or custom list).
struct AlertFields: View {
    private enum Choice: Hashable {
        case standard, none, custom
        case only(AlertSpecView)
    }

    /// Tracks explicit selection of "Custom" even when the single configured alert matches a preset pill.
    @State private var isCustom = false

    let form: EventForm

    var body: some View {
        EditorSection("Alert") {
            ChoicePills(label: "Alert", selection: choice, choices: choices)
            if choice.wrappedValue == .custom { rows }
            if form.alertsWereConverted {
                Text(
                    form.isAllDay
                        ? "Switched to all-day alerts."
                        : "Switched to timed alerts."
                )
                .font(Theme.Typeface.note)
                .foregroundStyle(.dazeMuted)
                .fixedSize(horizontal: false, vertical: true)
            }
            if form.isCalendarMuted {
                Text("Alerts are off for this calendar.")
                    .font(Theme.Typeface.note)
                    .foregroundStyle(.dazeMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let problem = form.problem(in: .alerts) { ProblemText(problem) }
        }
    }

    private var choice: Binding<Choice> {
        Binding {
            switch form.alertChoice {
            case .standard: .standard
            case .none: .none
            case .custom:
                if !isCustom, form.alertRows.count == 1, let spec = form.alertRows.first?.spec,
                    common.contains(where: { $0.spec == spec })
                {
                    .only(spec)
                } else {
                    .custom
                }
            }
        } set: { choice in
            isCustom = choice == .custom
            switch choice {
            case .standard: form.setAlertChoice(.standard)
            case .none: form.setAlertChoice(.none)
            case .custom: form.setAlertChoice(.custom)
            case .only(let spec): form.setOnlyAlert(spec)
            }
        }
    }

    private var choices: [ChoicePills<Choice>.Choice] {
        [
            .init(value: .standard, title: String(localized: "Default", comment: "Use the calendar’s default alerts.")),
            .init(value: .none, title: String(localized: "None", comment: "No alerts.")),
        ] + common.map { .init(value: .only($0.spec), title: $0.title) }
            + [.init(value: .custom, title: String(localized: "Custom"))]
    }

    private var common: [(spec: AlertSpecView, title: String)] {
        if form.isAllDay {
            let minute = AlertSpecView.defaultMinuteOfDay
            return [
                (.onDay(daysBefore: 0, minuteOfDay: minute), String(localized: "Same day")),
                (.onDay(daysBefore: 1, minuteOfDay: minute), String(localized: "Day before")),
            ]
        }
        return [10, 60, 1440].map {
            (.before(minutes: $0), AlertSpecView.length(minutes: Int($0), in: form.context))
        }
    }

    private var rows: some View {
        VStack(alignment: .leading, spacing: Theme.Space.s) {
            ForEach(form.alertRows) { row in
                AlertRowFields(
                    spec: row.spec, isAllDay: form.isAllDay, context: form.context,
                    change: { form.setAlert(id: row.id, to: $0) },
                    remove: { Theme.Motion.run { form.removeAlert(id: row.id) } })
            }
            Button("Add alert", icon: .plus) { Theme.Motion.run { form.addAlert() } }
                .buttonStyle(DazeButtonStyle(kind: .quiet, size: .small))
                .padding(.leading, -7)
        }
    }
}

struct AlertRowFields: View {
    let spec: AlertSpecView
    let isAllDay: Bool
    let context: DateContext
    let change: (AlertSpecView) -> Void
    let remove: () -> Void

    var body: some View {
        HStack(spacing: Theme.Space.s) {
            WrappingLine(spacing: Theme.Space.s) {
                if case .before(let minutes) = spec, !isAllDay {
                    MinutesBeforeFields(minutes: Int(minutes), context: context) {
                        change(.before(minutes: UInt32($0)))
                    }
                } else {
                    DayAndTimeFields(form: spec.onDayForm, context: context) {
                        change(.onDay(daysBefore: UInt32($0), minuteOfDay: UInt32($1)))
                    }
                }
            }
            Spacer(minLength: 0)
            Button("Remove alert", icon: .close, action: remove)
                .buttonStyle(DazeButtonStyle(kind: .quiet, size: .small, isIcon: true))
                .help("Remove alert")
        }
    }
}

/// Relative lead-time picker with common presets and a custom numeric duration mode.
private struct MinutesBeforeFields: View {
    private enum Unit: Int, CaseIterable {
        case minutes = 1
        case hours = 60
        case days = 1440

        var maximum: Int { AlertSpecView.maxDaysBefore * 1440 / rawValue }

        func label(_ count: Int) -> LocalizedStringKey {
            switch self {
            case .minutes: count == 1 ? "minute before" : "minutes before"
            case .hours: count == 1 ? "hour before" : "hours before"
            case .days: count == 1 ? "day before" : "days before"
            }
        }

        /// Largest whole unit that evenly divides `minutes`.
        init(for minutes: Int) {
            self = Self.allCases.last { minutes > 0 && minutes % $0.rawValue == 0 } ?? .minutes
        }
    }

    private static let common = [0, 5, 10, 15, 30, 60, 120, 1440, 2880, 10080]
    private static let customTag = -1

    /// Non-nil when editing a custom numeric offset.
    @State private var unit: Unit?

    let minutes: Int
    let context: DateContext
    let change: (Int) -> Void

    var body: some View {
        if let unit {
            NumberField(
                "Time before",
                value: Binding {
                    minutes / unit.rawValue
                } set: {
                    change($0 * unit.rawValue)
                }, in: 0...unit.maximum)
            ChoiceMenu(
                "Unit",
                selection: Binding {
                    unit
                } set: { new in
                    // Preserve the numeric count while switching units.
                    change(min(minutes / unit.rawValue, new.maximum) * new.rawValue)
                    self.unit = new
                }, current: Text(unit.label(minutes / unit.rawValue))
            ) {
                ForEach(Unit.allCases, id: \.self) { unit in
                    Text(unit.label(minutes / (self.unit ?? unit).rawValue)).tag(unit)
                }
            }
        } else {
            ChoiceMenu(
                "Alert",
                selection: Binding {
                    minutes
                } set: {
                    if $0 == Self.customTag { unit = Unit(for: minutes) } else { change($0) }
                }, current: Text(AlertSpecView.before(minutes: minutes, in: context))
            ) {
                ForEach(choices, id: \.self) { choice in
                    Text(AlertSpecView.before(minutes: choice, in: context)).tag(choice)
                }
                Divider()
                Text("Custom…").tag(Self.customTag)
            }
        }
    }

    private var choices: [Int] {
        Self.common.contains(minutes) ? Self.common : (Self.common + [minutes]).sorted()
    }
}

/// All-day alert picker specifying days before and time of day.
private struct DayAndTimeFields: View {
    private static let common = Array(0...7) + [14, 21, AlertSpecView.maxDaysBefore]

    let form: (daysBefore: Int, minuteOfDay: Int)
    let context: DateContext
    let change: (_ daysBefore: Int, _ minuteOfDay: Int) -> Void

    var body: some View {
        ChoiceMenu(
            "Alert day",
            selection: Binding(get: { form.daysBefore }, set: { change($0, form.minuteOfDay) }),
            current: Text(AlertSpecView.daysBefore(form.daysBefore, in: context))
        ) {
            ForEach(choices, id: \.self) { days in
                Text(AlertSpecView.daysBefore(days, in: context)).tag(days)
            }
        }
        Text("at", comment: "Between a day and a time of day: “1 day before at 9:00 AM”.")
        TimeButton(label: "Alert time", minute: form.minuteOfDay, context: context) {
            change(form.daysBefore, $0)
        }
    }

    private var choices: [Int] {
        Self.common.contains(form.daysBefore)
            ? Self.common : (Self.common + [form.daysBefore]).sorted()
    }
}
