import DazeFFI
import SwiftUI

/// Alert rules and default alerts for timed and all-day events.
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
            if let settings = model.settings.value {
                RulesSection(
                    rules: settings.rules, calendars: app.calendars, model: model,
                    edit: { editor = RuleEditorModel($0, engine: app.engine) })
                Section {
                    AlertListEditor(settings.appDefaults.timed, kind: .timed) { alerts in
                        Task { await model.setTimedDefaults(alerts) }
                    }
                } header: {
                    Text("Timed events")
                }
                Section {
                    AlertListEditor(settings.appDefaults.allDay, kind: .allDay) { alerts in
                        Task { await model.setAllDayDefaults(alerts) }
                    }
                } header: {
                    Text("All-day events")
                }
            }
        }
        .formStyle(.daze)
        .task(id: app.alertsRevision) { await model.load() }
        .sheet(item: $editor) { editor in
            RuleEditorSheet(model: editor, calendars: app.calendars).dazeSheet()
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
                Text("No rules")
                    .foregroundStyle(.dazeMuted)
            } else {
                VStack(spacing: 0) {
                    ForEach(rules, id: \.id) { rule in
                        RuleRow(
                            rule: rule, summary: wording.summary(of: rule),
                            missing: RuleWording.missingCalendars(
                                rule.calendarIds ?? [], among: known
                            ).count,
                            isFirst: rule.id == rules.first?.id,
                            isLast: rule.id == rules.last?.id, model: model
                        ) { edit(rule) }
                    }
                    .reorderable()
                }
                .reorderContainer(for: AlertRuleView.self, itemID: \.id) { difference in
                    Task { await model.move(difference.sources, before: difference.next) }
                }
            }
            Button("Add rule", icon: .plus) { edit(nil) }
                .buttonStyle(.dazeSmall)
        } header: {
            Text("Rules")
        } footer: {
            #if os(macOS)
                Text("Applied top to bottom. Drag to reorder.")
            #else
                Text("Applied top to bottom. Hold and drag to reorder.")
            #endif
        }
    }
}

private struct RuleRow: View {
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
                if !rule.name.isEmpty { Text(rule.name).font(Theme.Typeface.strong) }
                Text(summary)
                    .font(rule.name.isEmpty ? Theme.Typeface.body : Theme.Typeface.note)
                    .foregroundStyle(rule.name.isEmpty ? .dazeInk : .dazeMuted)
                if missing > 0 {
                    SettingsWarning(
                        message: missing == rule.calendarIds?.count
                            ? Text("All calendars for this rule were deleted.")
                            : Text("One or more calendars in this rule were deleted."))
                        .font(Theme.Typeface.note)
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
            .toggleStyle(DazeCheckStyle(showsLabel: false))
        } trailing: {
            Button("Edit", action: edit)
                .buttonStyle(.dazeSmall)
                .accessibilityLabel(
                    Text("Edit \(title)", comment: "Button. The variable is an alert rule's name."))
            ActionMenu(style: .dazeSmallIcon) {
                Label("More for \(title)", icon: .more)
            } rows: {
                actions(line: MenuLine())
            }
            .help("More actions")
        }
        .padding(.top, isFirst ? 0 : 9)
        .padding(.bottom, isLast ? 0 : 9)
        .overlay(alignment: .bottom) {
            if !isLast { Rectangle().fill(.dazeLine).frame(height: 1).accessibilityHidden(true) }
        }
        .background(.dazeWindow)
        .contentShape(.rect)
        .contextMenu {
            Button("Edit", action: edit)
            actions(line: Divider())
        }
    }

    private var title: String { rule.name.isEmpty ? summary : rule.name }

    @ViewBuilder private func actions(line: some View) -> some View {
        CommandButton("Move up") { Task { await model.move(ruleID: rule.id, by: -1) } }
            .disabled(isFirst)
        CommandButton("Move down") { Task { await model.move(ruleID: rule.id, by: 1) } }
            .disabled(isLast)
        line
        CommandButton("Delete", role: .destructive) { Task { await model.delete(ruleID: rule.id) } }
    }
}
