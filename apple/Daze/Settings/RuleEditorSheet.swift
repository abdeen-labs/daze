import DazeFFI
import SwiftUI

/// Creates or changes an alert rule.
struct RuleEditorSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.locale) private var locale

    @Bindable var model: RuleEditorModel
    let calendars: [CalendarView]

    var body: some View {
        #if os(macOS)
            sheet
        #else
            screen
        #endif
    }

    private var fields: some View {
        Form {
            Section {
                LabeledTextField("Name", text: $model.name, prompt: Text("Optional"))
                Toggle("Enabled", isOn: $model.enabled)
            }
            #if os(iOS)
                // On macOS this sits beside the action buttons.
                Section { status }
            #endif
            RuleCalendarsSection(model: model, calendars: calendars)
            RuleConditionsSection(model: model)
            Section("Alerts") {
                ChoicePills(
                    label: "Default alerts", selection: $model.action,
                    choices: [
                        .init(
                            value: RuleActionView.add,
                            title: String(localized: "Add to default alerts")),
                        .init(
                            value: RuleActionView.replace,
                            title: String(localized: "Replace default alerts")),
                    ])
                AlertListEditor(model.alerts, kind: .any) { model.alerts = $0 }
            }
        }
        .formStyle(.daze)
    }

    private var status: some View {
        RuleStatus(
            problem: model.failure.map { Text($0.message) }
                ?? model.problem.map { Text($0.message) },
            summary: RuleWording(locale: locale, calendars: calendars).summary(of: model.rule))
    }

    private func save() {
        Task { if await model.save() { dismiss() } }
    }

    #if os(macOS)
        private var sheet: some View {
            VStack(alignment: .leading, spacing: 0) {
                Text(title)
                    .font(Theme.Typeface.page)
                    .accessibilityAddTraits(.isHeader)
                    .padding(.horizontal, DazeFormStyle.margin)
                    .padding(.top, Theme.Space.xxl)
                    .padding(.bottom, Theme.Space.m)
                fields
                VStack(alignment: .leading, spacing: Theme.Space.l) {
                    status
                    SheetActions(
                        confirm: model.isNew ? "Add rule" : "Save", isWorking: model.isSaving,
                        canConfirm: model.problem == nil, cancel: { dismiss() }, action: save)
                }
                .padding(.horizontal, DazeFormStyle.margin)
                .padding(.vertical, Theme.Space.xxl)
            }
            .frame(width: 600, height: 660)
        }
    #else
        private var screen: some View {
            PhoneSheet(
                title, confirm: model.isNew ? "Add" : "Save", isWorking: model.isSaving,
                canConfirm: model.problem == nil, cancel: { dismiss() }, action: save
            ) {
                fields.scrollDismissesKeyboard(.interactively)
            }
        }
    #endif

    private var title: LocalizedStringKey { model.isNew ? "New rule" : "Edit rule" }
}

/// The rule in a sentence, or what is still missing from it.
private struct RuleStatus: View {
    let problem: Text?
    let summary: String

    var body: some View {
        Group {
            if let problem {
                SettingsWarning(message: problem)
            } else {
                Text(summary).foregroundStyle(.dazeMuted)
            }
        }
        // Room for two lines, so the window's buttons stay put as the sentence grows.
        .frame(maxWidth: .infinity, minHeight: 34, alignment: .topLeading)
        .fixedSize(horizontal: false, vertical: true)
    }
}

private struct RuleCalendarsSection: View {
    @Bindable var model: RuleEditorModel
    let calendars: [CalendarView]

    var body: some View {
        Section {
            FormPicker(
                "Calendars", selection: $model.coversAllCalendars,
                current: model.coversAllCalendars
                    ? Text("All calendars") : Text("Selected calendars")
            ) {
                Text("All calendars").tag(true)
                Text("Selected calendars").tag(false)
            }
            if !model.coversAllCalendars {
                WrappingLine(spacing: Theme.Control.pillSpacing) {
                    ForEach(calendars, id: \.id) { calendar in
                        Toggle(
                            calendar.name,
                            isOn: Binding(
                                get: { model.covers(calendar.id) },
                                set: { model.setCovers($0, calendarID: calendar.id) })
                        )
                        .toggleStyle(CalendarPillStyle(hex: calendar.color))
                    }
                }
                let missing = model.missingCalendars(among: calendars).count
                if missing > 0 {
                    TextWithActions {
                        SettingsWarning(
                            message: missing == 1
                                ? Text("1 deleted calendar.")
                                : Text("\(missing) deleted calendars."))
                    } actions: {
                        Button("Remove") { model.forgetMissingCalendars(among: calendars) }
                            .buttonStyle(.dazeSmall)
                    }
                }
            }
        } header: {
            Text("Conditions")
        }
    }
}

private struct RuleConditionsSection: View {
    let model: RuleEditorModel

    var body: some View {
        Section {
            if model.conditions.isEmpty {
                Text("Matches all events").foregroundStyle(.dazeMuted)
            } else if model.conditions.count > 1 {
                Text("Matches all conditions:").foregroundStyle(.dazeMuted)
            }
            ForEach(model.conditions) { row in
                ConditionRowView(row: row, model: model)
            }
            ActionMenu(style: .dazeSmall, edge: .leading) {
                Label("Add condition", icon: .plus)
            } rows: {
                ForEach(model.kindsToAdd, id: \.self) { kind in
                    CommandButton { model.addCondition(kind) } label: { Text(kind.name) }
                }
            }
            .disabled(model.kindsToAdd.isEmpty)
        }
    }
}
