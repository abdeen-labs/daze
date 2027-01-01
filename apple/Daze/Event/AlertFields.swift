import DazeFFI
import SwiftUI

#if os(macOS)
    /// Editor controls for event alerts (calendar default, none, presets, or custom list).
    struct AlertFields: View {
        /// Tracks explicit selection of "Custom" even when the single configured alert matches a preset pill.
        @State private var isCustom = false

        let form: EventForm

        var body: some View {
            EditorSection("Alert") {
                ChoicePills(
                    label: "Alert", selection: option,
                    choices: form.alertOptions.map { .init(value: $0, title: title(of: $0)) })
                if option.wrappedValue == .custom { CustomAlerts(form: form) }
                AlertNotes(form: form)
            }
        }

        private var option: Binding<AlertOption> {
            Binding {
                isCustom && form.alertChoice == .custom ? .custom : form.alertOption
            } set: {
                isCustom = $0 == .custom
                form.alertOption = $0
            }
        }

        private func title(of option: AlertOption) -> String {
            switch option {
            case .standard, .none, .custom: option.name
            case .only(.before(let minutes)):
                AlertSpecView.length(minutes: Int(minutes), in: form.context)
            case .only(.onDay(let days, _)):
                days == 0 ? String(localized: "Same day") : String(localized: "Day before")
            }
        }
    }
#else
    /// Compact iOS alert selector row that opens a sheet for custom alerts.
    struct EventAlertRow: View {
        @Environment(\.dynamicTypeSize) private var typeSize
        @State private var edit: CustomEdit<EventForm.AlertState>?

        @Bindable var form: EventForm

        var body: some View {
            VStack(alignment: .leading, spacing: Theme.Space.s) {
                ChoiceMenu("Alert", selection: option, current: Text(current), isRow: true) {
                    ForEach(form.alertOptions, id: \.self) { option in
                        Text(option == .custom ? String(localized: "Custom…") : title(of: option))
                            .tag(option)
                    }
                }
                AlertNotes(form: form)
            }
            .customPage("Custom alerts", editing: $form.alertState, edit: $edit) {
                CustomAlerts(form: form)
            }
        }

        private var option: Binding<AlertOption> {
            Binding {
                form.alertOption
            } set: { option in
                let saved = form.alertState
                form.alertOption = option
                if option == .custom { edit = CustomEdit(saved: saved, opened: form.alertState) }
            }
        }

        private var current: String {
            form.alertChoice == .custom
                ? form.alertRows.map { unbroken(description(of: $0.spec)) }
                    .formatted(
                        .list(type: .and, width: .narrow)
                            .locale(form.context.calendar.locale ?? .current))
                : title(of: form.alertOption)
        }

        /// Prevents line breaks inside individual alert labels except at accessibility text sizes.
        private func unbroken(_ text: String) -> String {
            typeSize.isAccessibilitySize ? text : text.replacing(" ", with: "\u{A0}")
        }

        private func title(of option: AlertOption) -> String {
            if case .only(let spec) = option { return description(of: spec) }
            return option.name
        }

        private func description(of spec: AlertSpecView) -> String {
            spec.description(isAllDay: form.isAllDay, in: form.context)
        }
    }
#endif

private enum AlertOption: Hashable {
    case standard, none, custom
    case only(AlertSpecView)

    var name: String {
        switch self {
        case .standard: String(localized: "Default", comment: "Use the calendar’s default alerts.")
        case .none: String(localized: "None", comment: "No alerts.")
        case .custom, .only: String(localized: "Custom")
        }
    }
}

extension EventForm {
    fileprivate var alertOptions: [AlertOption] {
        [.standard, .none] + commonAlerts.map(AlertOption.only) + [.custom]
    }

    fileprivate var alertOption: AlertOption {
        get {
            switch alertChoice {
            case .standard: return .standard
            case .none: return .none
            case .custom:
                guard alertRows.count == 1, let spec = alertRows.first?.spec,
                    commonAlerts.contains(spec)
                else { return .custom }
                return .only(spec)
            }
        }
        set {
            switch newValue {
            case .standard: setAlertChoice(.standard)
            case .none: setAlertChoice(.none)
            case .custom: setAlertChoice(.custom)
            case .only(let spec): setOnlyAlert(spec)
            }
        }
    }

    private var commonAlerts: [AlertSpecView] {
        isAllDay
            ? [0, 1].map {
                .onDay(daysBefore: $0, minuteOfDay: AlertSpecView.defaultMinuteOfDay)
            }
            : [10, 60, 1440].map { .before(minutes: $0) }
    }
}

/// Displays conversion notices, muted-calendar warnings, and validation errors for event alerts.
private struct AlertNotes: View {
    let form: EventForm

    var body: some View {
        if form.alertsWereConverted {
            FormNote(form.isAllDay ? "Switched to all-day alerts." : "Switched to timed alerts.")
        }
        if form.isCalendarMuted { FormNote("Alerts are off for this calendar.") }
        if let problem = form.problem(in: .alerts) { ProblemText(problem) }
    }
}

/// Editable list of custom event alerts with add and remove controls.
private struct CustomAlerts: View {
    let form: EventForm

    var body: some View {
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
