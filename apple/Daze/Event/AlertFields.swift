import DazeFFI
import SwiftUI

/// The event's own alerts, or the choice to follow the rules and defaults.
struct AlertFields: View {
    let form: EventForm

    var body: some View {
        EditorChoiceRow(
            "Alerts", systemImage: "bell",
            selection: Binding(get: { form.alertChoice }, set: form.setAlertChoice),
            current: Text(Self.name(form.alertChoice)),
            help: "Default follows your alert rules and the calendar’s own alerts."
        ) {
            ForEach([EventForm.AlertChoice.standard, .none, .custom], id: \.self) {
                Text(Self.name($0)).tag($0)
            }
        }
        if form.alertChoice == .custom {
            ForEach(form.alertRows) { row in
                EditorNote {
                    AlertRowFields(
                        spec: row.spec, isAllDay: form.isAllDay, context: form.context,
                        change: { form.setAlert(id: row.id, to: $0) },
                        remove: { form.removeAlert(id: row.id) })
                }
                // Its menu lines up with the one above.
                .menuOutdent()
            }
            EditorNote {
                Button("Add Alert", systemImage: "plus") { form.addAlert() }
                    .editorButtonStyle()
                if form.alertsWereConverted {
                    Text(
                        form.isAllDay
                            ? "Your alerts now go off at a time of day, because the event is all-day."
                            : "Your alerts now count back from the event’s start time."
                    )
                    .font(Theme.Typeface.note)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        if let problem = form.problem(in: .alerts) { EditorNote { ProblemText(problem) } }
    }

    private static func name(_ choice: EventForm.AlertChoice) -> LocalizedStringKey {
        switch choice {
        case .standard: "Default"
        case .none: "None"
        case .custom: "Custom"
        }
    }
}

private struct AlertRowFields: View {
    let spec: AlertSpecView
    let isAllDay: Bool
    let context: DateContext
    let change: (AlertSpecView) -> Void
    let remove: () -> Void

    var body: some View {
        HStack(spacing: Theme.Space.s) {
            ControlRow {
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
            Spacer()
            Button("Remove Alert", systemImage: "minus.circle", action: remove)
                .iconButtonStyle()
                .help("Remove this alert")
        }
    }
}

/// A length of time before the start: common ones in a menu, any other as a number.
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

        /// The largest unit that needs no fraction.
        init(for minutes: Int) {
            self = Self.allCases.last { minutes > 0 && minutes % $0.rawValue == 0 } ?? .minutes
        }
    }

    private static let common = [0, 5, 10, 15, 30, 60, 120, 1440, 2880, 10080]
    private static let customTag = -1

    /// Set while the person enters a number of their own.
    @State private var unit: Unit?

    let minutes: Int
    let context: DateContext
    let change: (Int) -> Void

    var body: some View {
        if let unit {
            NumberField(
                "Time Before",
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
                    // Keep the number and change what it counts.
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

/// A time of day some days before.
private struct DayAndTimeFields: View {
    private static let common = Array(0...7) + [14, 21, AlertSpecView.maxDaysBefore]

    let form: (daysBefore: Int, minuteOfDay: Int)
    let context: DateContext
    let change: (_ daysBefore: Int, _ minuteOfDay: Int) -> Void

    var body: some View {
        ChoiceMenu(
            "Alert Day",
            selection: Binding(get: { form.daysBefore }, set: { change($0, form.minuteOfDay) }),
            current: Text(AlertSpecView.daysBefore(form.daysBefore, in: context))
        ) {
            ForEach(choices, id: \.self) { days in
                Text(AlertSpecView.daysBefore(days, in: context)).tag(days)
            }
        }
        Text("at", comment: "Between a day and a time of day: “1 day before at 9:00 AM”.")
        DatePicker(
            "Alert Time",
            selection: Binding {
                WallTime(minutes: form.minuteOfDay).gmtDate
            } set: {
                var time = WallTime(minutes: 0)
                time.gmtDate = $0
                change(form.daysBefore, time.minuteOfDay)
            }, displayedComponents: .hourAndMinute
        )
        .labelsHidden()
    }

    private var choices: [Int] {
        Self.common.contains(form.daysBefore)
            ? Self.common : (Self.common + [form.daysBefore]).sorted()
    }
}
