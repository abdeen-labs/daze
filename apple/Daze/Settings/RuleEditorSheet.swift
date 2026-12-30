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
                Toggle("Use this rule", isOn: $model.enabled)
            }
            #if os(iOS)
                // On the Mac this is beside the buttons.
                Section { status }
            #endif
            RuleCalendarsSection(model: model, calendars: calendars)
            RuleConditionsSection(model: model)
            Section("What Happens") {
                Picker("Default alerts", selection: $model.action) {
                    Text("Keep them and add these alerts").tag(RuleActionView.add)
                    Text("Replace them with these alerts").tag(RuleActionView.replace)
                }
                #if os(macOS)
                    .pickerStyle(.radioGroup)
                #else
                    .pickerStyle(.inline)
                    .labelsHidden()
                #endif
                AlertListEditor(model.alerts, kind: .any) { model.alerts = $0 }
            }
        }
        .formStyle(.grouped)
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
            VStack(spacing: 0) {
                fields
                Divider()
                VStack(alignment: .leading, spacing: 12) {
                    status
                    HStack {
                        Spacer()
                        Button("Cancel", role: .cancel) { dismiss() }
                            .formButtonStyle()
                            .keyboardShortcut(.cancelAction)
                        Button(model.isNew ? "Add Rule" : "Save", action: save)
                        .mainButtonStyle()
                        .keyboardShortcut(.defaultAction)
                        .disabled(model.problem != nil || model.isSaving)
                    }
                }
                .padding(20)
            }
            .frame(width: 580, height: 640)
        }
    #else
        private var screen: some View {
            NavigationStack {
                fields
                    .scrollDismissesKeyboard(.interactively)
                    .navigationTitle(model.isNew ? "New Rule" : "Edit Rule")
                    .navigationBarTitleDisplayMode(.inline)
                    .keepsBarButtons()
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Cancel", role: .cancel) { dismiss() }
                        }
                        ToolbarItem(placement: .confirmationAction) {
                            Button(model.isNew ? "Add" : "Save", action: save)
                                .disabled(model.problem != nil || model.isSaving)
                        }
                    }
            }
        }
    #endif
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
                Text(summary).foregroundStyle(.secondary)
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
                    ? Text("All calendars") : Text("Only some calendars")
            ) {
                Text("All calendars").tag(true)
                Text("Only some calendars").tag(false)
            }
            if !model.coversAllCalendars {
                ForEach(calendars, id: \.id) { calendar in
                    CalendarChoice(
                        name: calendar.name, color: calendar.color,
                        isOn: Binding(
                            get: { model.covers(calendar.id) },
                            set: { model.setCovers($0, calendarID: calendar.id) }))
                }
                let missing = model.missingCalendars(among: calendars).count
                if missing > 0 {
                    TextWithActions {
                        SettingsWarning(
                            message: missing == 1
                                ? Text("This rule names a calendar that no longer exists.")
                                : Text("This rule names \(missing) calendars that no longer exist."))
                    } actions: {
                        Button("Remove") { model.forgetMissingCalendars(among: calendars) }
                            .formButtonStyle(small: true)
                    }
                }
            }
        } header: {
            Text("Which Events")
        }
    }
}

private struct CalendarChoice: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    let name: String
    let color: String
    @Binding var isOn: Bool

    var body: some View {
        Toggle(isOn: $isOn) {
            HStack(spacing: 7) {
                Circle()
                    .fill(EventPalette(hex: color, colorScheme, contrast).mark.color)
                    .frame(width: 10, height: 10)
                Text(name).shortenedOnMac()
            }
        }
        .checkboxStyle()
    }
}

private struct RuleConditionsSection: View {
    let model: RuleEditorModel

    var body: some View {
        Section {
            if model.conditions.isEmpty {
                Text("Every event. Add conditions to narrow this down.").foregroundStyle(.secondary)
            } else if model.conditions.count > 1 {
                Text("Events that meet all of these conditions:").foregroundStyle(.secondary)
            }
            ForEach(model.conditions) { row in
                ConditionRowView(row: row, model: model)
            }
            Menu("Add Condition") {
                ForEach(model.kindsToAdd, id: \.self) { kind in
                    Button { model.addCondition(kind) } label: { Text(kind.name) }
                }
            }
            .addMenuStyle()
            .fixedSize()
            .disabled(model.kindsToAdd.isEmpty)
        }
    }
}
