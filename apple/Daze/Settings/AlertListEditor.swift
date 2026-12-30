import DazeFFI
import SwiftUI

/// Edits a list of alerts, as rows of a form section. An empty list means no alerts.
///
/// The rows' rules are in `AlertRows`; this only draws them. `onChange` gets the whole
/// list after every change.
struct AlertListEditor: View {
    @Environment(\.locale) private var locale
    @State private var rows: AlertRows

    let alerts: [AlertSpecView]
    let onChange: ([AlertSpecView]) -> Void

    init(
        _ alerts: [AlertSpecView], kind: AlertListKind,
        onChange: @escaping ([AlertSpecView]) -> Void
    ) {
        self.alerts = alerts
        self.onChange = onChange
        rows = AlertRows(alerts, kind: kind)
    }

    var body: some View {
        ForEach(rows.rows) { row in
            AlertRow(row: row, description: wording.alert(row.spec)) { change in
                apply(change)
            }
        }
        HStack {
            AddAlertButton(styles: rows.kind.styles) { style in apply { $0.add(style) } }
            Spacer()
            if let refused = rows.refused {
                Text("There’s already an alert \(wording.alert(refused)).",
                     comment: "The variable is when an alert comes, such as “10 minutes before”.")
                    .foregroundStyle(.secondary)
            } else if rows.rows.isEmpty {
                Text("No alerts")
                    .foregroundStyle(.secondary)
            }
        }
        .onChange(of: alerts) { rows.sync(with: alerts) }
    }

    private var wording: AlertPhrases { AlertPhrases(locale: locale) }

    /// Makes a change and returns the rows as they are after it.
    @discardableResult
    private func apply(_ change: (inout AlertRows) -> Void) -> AlertRows {
        var changed = rows
        change(&changed)
        let isNew = changed.specs != rows.specs
        rows = changed
        if isNew { onChange(changed.specs) }
        return changed
    }
}

private struct AddAlertButton: View {
    let styles: [AlertStyle]
    let add: (AlertStyle) -> Void

    var body: some View {
        if styles.count == 1 {
            Button("Add Alert") { add(styles[0]) }
                .formButtonStyle()
        } else {
            Menu("Add Alert") {
                Button("Time Before Event") { add(.relative) }
                Button("Day and Time") { add(.dayAndTime) }
            }
            .addMenuStyle()
            .fixedSize()
        }
    }
}

private struct AlertRow: View {
    let row: AlertRows.Row
    /// The alert in words, for VoiceOver.
    let description: String
    let apply: ((inout AlertRows) -> Void) -> AlertRows

    var body: some View {
        HStack(spacing: 6) {
            ControlRow {
                switch row.spec {
                case .before:
                    RelativeAlertControls(row: row, apply: apply)
                case .onDay(let days, let minute):
                    DayAlertControls(
                        id: row.id, daysBefore: Int(days), minuteOfDay: Int(minute), apply: apply)
                }
            }
            Spacer()
            Button("Remove", systemImage: "minus.circle") { _ = apply { $0.remove(row.id) } }
                .iconButtonStyle()
                .help("Remove this alert")
                .accessibilityLabel(
                    Text("Remove alert \(description)",
                         comment: "Button. The variable is when an alert comes, such as “10 minutes before”."))
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(
            Text("Alert \(description)",
                 comment: "The variable is when an alert comes, such as “10 minutes before”."))
    }
}

private struct RelativeAlertControls: View {
    let row: AlertRows.Row
    let apply: ((inout AlertRows) -> Void) -> AlertRows

    var body: some View {
        if row.form != .atStart {
            AmountField("Amount", amount: row.amount) { amount, isTyping in
                let rows = apply { $0.setAmount(amount, of: row.id, isTyping: isTyping) }
                return rows.rows.first { $0.id == row.id }?.amount ?? amount
            } onStep: { direction in
                _ = apply { $0.step(row.id, by: direction) }
            }
        }
        PhrasePicker(
            "When",
            selection: Binding(
                get: { row.form ?? .atStart },
                set: { form in _ = apply { $0.setForm(form, of: row.id) } }),
            current: Text((row.form ?? .atStart).label(amount: row.amount))
        ) {
            ForEach(RelativeForm.choices, id: \.self) { form in
                Text(form.label(amount: row.amount)).tag(form)
            }
        }
    }
}

private struct DayAlertControls: View {
    @Environment(\.locale) private var locale

    let id: Int
    let daysBefore: Int
    let minuteOfDay: Int
    let apply: ((inout AlertRows) -> Void) -> AlertRows

    var body: some View {
        let context = AlertPhrases(locale: locale).context
        PhrasePicker(
            "Day",
            selection: Binding(
                get: { daysBefore },
                set: { days in _ = apply { $0.setDaysBefore(days, of: id) } }),
            current: Text(AlertSpecView.daysBefore(daysBefore, in: context))
        ) {
            ForEach(0...AlertRows.maxDays, id: \.self) { days in
                Text(AlertSpecView.daysBefore(days, in: context)).tag(days)
            }
        }
        Text("at", comment: "Between a day and a time of day: “1 day before at 9:00 AM”.")
        TimeOfDayField("Time", minuteOfDay: minuteOfDay) { minute in
            _ = apply { $0.setMinuteOfDay(minute, of: id) }
        }
    }
}

private extension RelativeForm {
    /// Follows the number in the field before it.
    func label(amount: Int) -> LocalizedStringResource {
        switch self {
        case .atStart: "At the start"
        case .before(.minutes): amount == 1 ? "minute before" : "minutes before"
        case .before(.hours): amount == 1 ? "hour before" : "hours before"
        case .before(.days): amount == 1 ? "day before" : "days before"
        case .before(.weeks): amount == 1 ? "week before" : "weeks before"
        }
    }
}
