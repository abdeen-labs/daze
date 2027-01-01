import DazeFFI
import SwiftUI

/// Settings pane for managing calendar mirroring rules.
struct MirroringSettingsView: View {
    @Environment(AppModel.self) private var app
    @State private var model: MirroringSettingsModel
    @State private var editor: MirroringEditorModel?

    init(commands: SettingsCommands) {
        model = MirroringSettingsModel(commands: commands)
    }

    var body: some View {
        Form {
            if let rules = model.rules.value {
                RulesSection(rules: rules, calendars: app.calendars, model: model) { rule in
                    editor = MirroringEditorModel(
                        rule, others: rules.filter { $0.id != rule?.id }, engine: app.engine)
                }
                Section {
                    Toggle(
                        isOn: Binding(
                            get: { model.showsCopies.value },
                            set: { on in Task { await model.setShowsCopies(on) } })
                    ) {
                        LabelWithNote(
                            "Show mirrored copies",
                            note: "When off, copies are hidden while the source calendar is visible.")
                    }
                }
            }
        }
        .formStyle(.daze)
        .task(id: app.settingsRevision) { await model.keepLoading() }
        .sheet(item: $editor) { editor in
            MirroringEditorSheet(
                model: editor, calendars: app.calendars, destinations: Set(model.destinations),
                canSync: app.sync.state.phase == .member
            ) { rule, keepingCopies in
                Task { await model.delete(ruleID: rule.id, keepingCopies: keepingCopies) }
            }
            .dazeSheet()
        }
    }
}

extension View {
    /// Presents a confirmation dialog asking whether to keep copies before deleting a rule.
    func deletesMirroringRule(
        _ rule: Binding<MirroringRuleView?>,
        delete: @escaping (_ rule: MirroringRuleView, _ keepingCopies: Bool) -> Void
    ) -> some View {
        question({ Text("Delete “\(MirroringWording.title(of: $0))”?") }, presenting: rule) { rule in
            CommandButton("Delete rule and copies", role: .destructive) { delete(rule, false) }
            CommandButton("Delete rule, keep copies") { delete(rule, true) }
            CommandButton("Cancel", role: .cancel) {}
        } message: { _ in
            Text("Kept copies become regular editable events.")
        }
    }
}

private struct RulesSection: View {
    @State private var pendingDeletion: MirroringRuleView?

    let rules: [MirroringRuleView]
    let calendars: [CalendarView]
    let model: MirroringSettingsModel
    /// Opens the editor for an existing rule, or a new rule when nil.
    let edit: (MirroringRuleView?) -> Void

    var body: some View {
        Section {
            if rules.isEmpty {
                Text("No mirroring rules.")
                    .foregroundStyle(.dazeMuted)
            } else {
                VStack(spacing: 0) {
                    ForEach(rules, id: \.id) { rule in
                        MirroringRow(
                            rule: rule, isFirst: rule.id == rules.first?.id,
                            isLast: rule.id == rules.last?.id, model: model,
                            edit: { edit(rule) },
                            delete: { pendingDeletion = rule })
                    }
                }
            }
            // Attach the confirmation dialog to a single row; modifiers on a Section apply to every row.
            Button("Add rule", icon: .plus) { edit(nil) }
                .buttonStyle(.dazeSmall)
                .disabled(calendars.count < 2 || model.destinations.isEmpty)
                .deletesMirroringRule($pendingDeletion) { rule, keepingCopies in
                    Task { await model.delete(ruleID: rule.id, keepingCopies: keepingCopies) }
                }
        }
    }
}

private struct MirroringRow: View {
    let rule: MirroringRuleView
    let isFirst: Bool
    let isLast: Bool
    let model: MirroringSettingsModel
    let edit: () -> Void
    let delete: () -> Void

    var body: some View {
        WordsBetweenControls {
            Button(action: edit) {
                LinkLine { words }
                    .padding(.vertical, Self.space)
                    .contentShape(.rect)
            }
            .buttonStyle(PressStyle())
            .focusRing(.rect(cornerRadius: Theme.Radius.field))
            .accessibilityHint("Opens the rule")
        } leading: {
        } trailing: {
            Toggle(
                title,
                isOn: Binding(
                    get: { rule.enabled },
                    set: { on in Task { await model.setEnabled(on, ruleID: rule.id) } })
            )
            .toggleStyle(.dazeBareSwitch)
        }
        // Negate outer padding already provided by the parent form section.
        .padding(.top, isFirst ? -Self.space : 0)
        .padding(.bottom, isLast ? -Self.space : 0)
        .overlay(alignment: .bottom) {
            if !isLast { Rectangle().fill(.dazeLine).frame(height: 1).accessibilityHidden(true) }
        }
        .contentShape(.rect)
        .contextMenu {
            Button("Edit", action: edit)
            Button("Delete…", role: .destructive, action: delete)
        }
    }

    private static let space: CGFloat = 9
    private var title: String { MirroringWording.title(of: rule) }

    private var words: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(Theme.Typeface.strong)
            if rule.name != nil {
                FormNote(
                    Text(
                        MirroringWording.route(from: rule.source.name, to: rule.destination.name)))
            }
            MirroringStatusLine(rule: rule)
        }
        .fixedSize(horizontal: false, vertical: true)
        .opacity(rule.enabled ? 1 : 0.6)
        .accessibilityElement(children: .combine)
    }
}

private struct MirroringStatusLine: View {
    @Environment(\.locale) private var locale

    let rule: MirroringRuleView

    var body: some View {
        // Refresh relative timestamps every minute.
        TimelineView(.everyMinute) { timeline in
            let status = MirroringWording(locale: locale).status(
                of: rule, now: max(timeline.date, .now))
            Group {
                if status.isWarning {
                    SettingsWarning(message: Text(status.text))
                } else {
                    Text(status.text).foregroundStyle(.dazeMuted)
                }
            }
            .font(Theme.Typeface.note)
        }
    }
}

#if DEBUG
    #Preview("Mirroring") {
        MirroringPreview()
    }

    private struct MirroringPreview: View {
        @State private var model = AppModel(engine: EngineClient { SampleEngine() })

        var body: some View {
            MirroringSettingsView(commands: SettingsCommands(engine: model.engine))
                .environment(model)
                .floatingHost()
                .frame(width: 676, height: 628)
                .task { await model.start() }
        }
    }
#endif
