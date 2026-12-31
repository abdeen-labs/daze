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
                model: editor, calendars: app.calendars, destinations: Set(model.destinations)
            )
            .dazeSheet()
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
                .question(
                    { Text("Delete “\(MirroringWording.title(of: $0))”?") },
                    presenting: $pendingDeletion
                ) { rule in
                    CommandButton("Delete rule and copies", role: .destructive) {
                        Task { await model.delete(ruleID: rule.id, keepingCopies: false) }
                    }
                    CommandButton("Delete rule, keep copies") {
                        Task { await model.delete(ruleID: rule.id, keepingCopies: true) }
                    }
                    CommandButton("Cancel", role: .cancel) {}
                } message: { _ in
                    Text("Kept copies become regular editable events.")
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
            VStack(alignment: .leading, spacing: Theme.Space.m) {
                words
                if rule.enabled, let candidate = rule.candidate {
                    MirroringConfirmation(rule: rule, candidate: candidate) {
                        Task {
                            await model.confirm(calendarID: candidate.calendarId, ruleID: rule.id)
                        }
                    }
                }
            }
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
                    Text("Edit \(title)", comment: "Button. The variable is a mirroring rule's name."))
            Button("Delete \(title)", icon: .trash, action: delete)
                .buttonStyle(.dazeIcon)
                .help("Delete")
        }
        .padding(.top, isFirst ? 0 : 9)
        .padding(.bottom, isLast ? 0 : 9)
        .overlay(alignment: .bottom) {
            if !isLast { Rectangle().fill(.dazeLine).frame(height: 1).accessibilityHidden(true) }
        }
        .contentShape(.rect)
        .contextMenu {
            Button("Edit", action: edit)
            Button("Delete…", role: .destructive, action: delete)
        }
    }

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

/// Prompts the user to confirm a candidate iCloud source calendar for a synced rule.
private struct MirroringConfirmation: View {
    let rule: MirroringRuleView
    let candidate: MirroringCandidateView
    let confirm: () -> Void

    var body: some View {
        let question = MirroringWording.question(about: candidate, for: rule)
        VStack(alignment: .leading, spacing: Theme.Space.m) {
            WrappingLine(spacing: Theme.Space.m) {
                HStack(spacing: Theme.Space.m) {
                    CalendarDot(hex: candidate.color)
                    Text(candidate.name).lineLimit(2)
                }
                if let facts = question.facts { Text(facts).foregroundStyle(.dazeMuted) }
            }
            .accessibilityElement(children: .combine)
            ForEach(question.warnings, id: \.self) { warning in
                SettingsWarning(message: Text(warning)).font(Theme.Typeface.note)
            }
            FormNote(Text(question.purpose))
            Button("Use this calendar", action: confirm)
                .buttonStyle(.dazeSmall)
                .accessibilityLabel(
                    Text(
                        "Use this calendar for \(MirroringWording.title(of: rule))",
                        comment: "Button. The variable is a mirroring rule's name."))
        }
        .fixedSize(horizontal: false, vertical: true)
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
