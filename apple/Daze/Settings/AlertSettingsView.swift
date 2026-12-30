import DazeFFI
import SwiftUI

/// The alerts page: how alerts are chosen, the app's defaults, and the rules.
struct AlertSettingsView: View {
    @Environment(AppModel.self) private var app
    @State private var model: AlertSettingsModel
    @State private var editor: RuleEditorModel?

    init(commands: SettingsCommands) {
        model = AlertSettingsModel(commands: commands)
    }

    var body: some View {
        Form {
            #if os(iOS)
                PushPermissionSection()
            #endif
            AlertOrderSection()
            if let settings = model.settings.value {
                RulesSection(
                    rules: settings.rules, calendars: app.calendars, model: model,
                    edit: { editor = RuleEditorModel($0, engine: app.engine) })
                Section {
                    AlertListEditor(settings.appDefaults.timed, kind: .timed) { alerts in
                        Task { await model.setTimedDefaults(alerts) }
                    }
                } header: {
                    Text("App Default for Timed Events")
                }
                Section {
                    AlertListEditor(settings.appDefaults.allDay, kind: .allDay) { alerts in
                        Task { await model.setAllDayDefaults(alerts) }
                    }
                } header: {
                    Text("App Default for All-Day Events")
                }
            }
        }
        .formStyle(.grouped)
        .task(id: app.alertsRevision) { await model.load() }
        .sheet(item: $editor) { editor in
            RuleEditorSheet(model: editor, calendars: app.calendars)
        }
    }
}

private struct AlertOrderSection: View {
    var body: some View {
        Section {
            VStack(alignment: .leading, spacing: 4) {
                Text("How Daze Chooses Alerts").font(.headline)
                Group {
                    Text("1. The event’s own alerts, if it has any. Nothing else applies then.")
                    Text("2. The rules below, from the top. The first match that replaces the default alerts is used instead of them, and every match that adds alerts adds its own.")
                    Text("3. The calendar’s default alerts.")
                    Text("4. The app default, for calendars without their own.")
                }
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

private struct RulesSection: View {
    @Environment(\.locale) private var locale

    let rules: [AlertRuleView]
    let calendars: [CalendarView]
    let model: AlertSettingsModel
    /// Opens a rule, or a new one when it is nil.
    let edit: (AlertRuleView?) -> Void

    var body: some View {
        let wording = RuleWording(locale: locale, calendars: calendars)
        let known = Set(calendars.map(\.id))
        Section {
            if rules.isEmpty {
                Text("No rules yet. A rule can, for example, add an earlier alert to every event with a location.")
                    .foregroundStyle(.secondary)
            } else {
                #if os(macOS)
                    VStack(spacing: 0) {
                        rows(wording, known)
                            .reorderable()
                    }
                    .reorderContainer(for: AlertRuleView.self, itemID: \.id) { difference in
                        let next: String? =
                            switch difference.destination.position {
                            case .before(let id): id
                            case .end: nil
                            }
                        Task { await model.move(difference.sources, before: next) }
                    }
                #else
                    rows(wording, known)
                        .onMove { source, destination in
                            let ids = rules.map(\.id)
                            Task {
                                await model.move(
                                    source.map { ids[$0] },
                                    before: destination < ids.count ? ids[destination] : nil)
                            }
                        }
                #endif
            }
            Button("Add Rule…") { edit(nil) }
                .formButtonStyle()
        } header: {
            Text("Rules")
            #if os(macOS)
                Text("From the highest priority to the lowest. Drag to change the order.")
            #endif
        } footer: {
            #if os(iOS)
                Text("From the highest priority to the lowest. Touch and hold a rule to drag it.")
            #endif
        }
    }

    private func rows(_ wording: RuleWording, _ known: Set<String>)
        -> ForEach<[AlertRuleView], String, RuleRow>
    {
        ForEach(rules, id: \.id) { rule in
            RuleRow(
                rule: rule, summary: wording.summary(of: rule),
                missing: RuleWording.missingCalendars(rule.calendarIds ?? [], among: known).count,
                isFirst: rule.id == rules.first?.id, isLast: rule.id == rules.last?.id,
                model: model
            ) {
                edit(rule)
            }
        }
    }
}

fileprivate struct RuleRow: View {
    let rule: AlertRuleView
    let summary: String
    /// How many of the rule's calendars no longer exist.
    let missing: Int
    let isFirst: Bool
    let isLast: Bool
    let model: AlertSettingsModel
    let edit: () -> Void

    var body: some View {
        WordsBetweenControls {
            VStack(alignment: .leading, spacing: 2) {
                if !rule.name.isEmpty { Text(rule.name) }
                Text(summary)
                    .font(rule.name.isEmpty ? .body : .callout)
                    .foregroundStyle(rule.name.isEmpty ? .primary : .secondary)
                if missing > 0 {
                    SettingsWarning(
                        message: missing == rule.calendarIds?.count
                            ? Text("This rule does nothing, because its calendars no longer exist.")
                            : Text("This rule names a calendar that no longer exists."))
                        .font(.callout)
                }
            }
            .fixedSize(horizontal: false, vertical: true)
            .opacity(rule.enabled ? 1 : 0.6)
            .accessibilityElement(children: .combine)
        } leading: {
            Toggle(
                isOn: Binding(
                    get: { rule.enabled },
                    set: { on in Task { await model.setEnabled(on, ruleID: rule.id) } })
            ) {
                Text(title)
            }
            .labelsHidden()
            .checkboxStyle()
        } trailing: {
            Button("Edit…", action: edit)
                #if os(macOS)
                    .formButtonStyle(small: true)
                #else
                    // Any other style would make the whole row the button.
                    .buttonStyle(.borderless)
                #endif
                .accessibilityLabel(Text("Edit \(title)", comment: "Button. The variable is an alert rule's name."))
            Menu {
                actions
            } label: {
                Label("More for \(title)", systemImage: "ellipsis")
                    #if os(iOS)
                        .frame(minWidth: 30, minHeight: 44)
                    #endif
            }
            .menuStyle(.button)
            .menuIndicator(.hidden)
            .iconButtonStyle()
            .fixedSize()
            .help("More actions")
        }
        #if os(macOS)
            .padding(.vertical, 7)
            .overlay(alignment: .bottom) { if !isLast { Divider() } }
        #endif
        .contentShape(.rect)
        .contextMenu {
            Button("Edit…", action: edit)
            actions
        }
    }

    private var title: String { rule.name.isEmpty ? summary : rule.name }

    @ViewBuilder private var actions: some View {
        Button("Move Up") { Task { await model.move(ruleID: rule.id, by: -1) } }
            .disabled(isFirst)
        Button("Move Down") { Task { await model.move(ruleID: rule.id, by: 1) } }
            .disabled(isLast)
        Divider()
        Button("Delete", role: .destructive) { Task { await model.delete(ruleID: rule.id) } }
    }
}
