import DazeFFI
import SwiftUI

/// Sheet for creating or editing a mirroring rule.
struct MirroringEditorSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var pendingDeletion: MirroringRuleView?

    @Bindable var model: MirroringEditorModel
    let calendars: [CalendarView]
    /// Calendar IDs eligible to act as mirroring destinations.
    let destinations: Set<String>
    /// Whether the device is signed in to an account that supports rule syncing.
    let canSync: Bool
    /// Invoked after the sheet dismisses once the user confirms rule deletion.
    let delete: (_ rule: MirroringRuleView, _ keepingCopies: Bool) -> Void

    var body: some View {
        #if os(macOS)
            sheet
        #else
            screen
        #endif
    }

    private var fields: some View {
        Form {
            #if os(iOS)
                // On macOS, validation status renders above the bottom action buttons.
                if problem != nil { Section { status } }
            #endif
            Section {
                LabeledTextField("Name", text: $model.name, prompt: Text("Optional"))
                Toggle("Enabled", isOn: $model.enabled)
                if canSync {
                    Toggle(isOn: $model.synced) {
                        LabelWithNote(
                            "Sync this rule", note: "When off, this rule applies only to this device.")
                    }
                }
            }
            if let rule = model.rule {
                FixedCalendarsSection(rule: rule)
            } else {
                CalendarsSection(model: model, calendars: calendars, destinations: destinations)
            }
            EventsSection(model: model)
            CopiesSection(model: model)
            if let rule = model.rule {
                Section {
                    Button("Delete rule", role: .destructive) { pendingDeletion = rule }
                        .buttonStyle(.dazeSecondary)
                        .deletesMirroringRule($pendingDeletion) { rule, keepingCopies in
                            dismiss()
                            delete(rule, keepingCopies)
                        }
                }
            }
        }
        .formStyle(.daze)
    }

    private var problem: Text? {
        model.failure.map { Text($0.message) } ?? model.problem.map { Text($0.message) }
    }

    @ViewBuilder private var status: some View {
        if let problem { SettingsWarning(message: problem) }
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
                    status.frame(maxWidth: .infinity, minHeight: 17, alignment: .topLeading)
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

    private var title: LocalizedStringKey {
        model.isNew ? "New mirroring rule" : "Edit mirroring rule"
    }
}

// MARK: - Calendars

private struct CalendarsSection: View {
    @Bindable var model: MirroringEditorModel
    let calendars: [CalendarView]
    let destinations: Set<String>

    var body: some View {
        Section {
            CalendarPicker(
                "Copy from", selection: $model.sourceID,
                calendars: calendars.filter { $0.source != .birthdays })
            CalendarPicker(
                "Copy to", selection: $model.destinationID,
                calendars: calendars.filter {
                    destinations.contains($0.id) && $0.id != model.sourceID
                })
        } header: {
            Text("Calendars")
        } footer: {
            Text("Copies can’t be added to iCloud or subscribed calendars.")
        }
    }
}

private struct CalendarPicker: View {
    let label: LocalizedStringKey
    @Binding var selection: String?
    let calendars: [CalendarView]

    init(_ label: LocalizedStringKey, selection: Binding<String?>, calendars: [CalendarView]) {
        self.label = label
        _selection = selection
        self.calendars = calendars
    }

    var body: some View {
        let groups = CalendarGroup.groups(of: calendars)
        let group = groups.first { $0.calendars.contains { $0.id == selection } }
        let chosen = calendars.first { $0.id == selection }
        FormPicker(
            label, note: groups.count > 1 ? group.map { Text($0.title) } : nil,
            selection: $selection, current: chosen.map { Text($0.name) } ?? Text("Choose"),
            hex: chosen?.color
        ) {
            ForEach(groups) { group in
                Section {
                    ForEach(group.calendars, id: \.id) { calendar in
                        HStack(spacing: Theme.Space.m) {
                            CalendarDot(hex: calendar.color)
                            Text(calendar.name)
                        }
                        .tag(calendar.id as String?)
                    }
                } header: {
                    if groups.count > 1 { Text(group.title) }
                }
            }
        }
    }
}

/// Read-only calendar display for an existing rule.
private struct FixedCalendarsSection: View {
    let rule: MirroringRuleView

    var body: some View {
        Section {
            row("Copy from", rule.source)
            row("Copy to", rule.destination)
        } header: {
            Text("Calendars")
        } footer: {
            Text("To use other calendars, add another rule.")
        }
    }

    private func row(_ label: LocalizedStringKey, _ calendar: MirroredCalendarView) -> some View {
        LabeledContent {
            HStack(spacing: Theme.Space.m) {
                if let color = calendar.color { CalendarDot(hex: color) }
                Text(calendar.name)
            }
            .accessibilityElement(children: .combine)
        } label: {
            Text(label)
            if let account = calendar.accountName { FormNote(Text(account)) }
        }
    }
}

// MARK: - Options

private struct EventsSection: View {
    @Bindable var model: MirroringEditorModel

    var body: some View {
        Section {
            FormPicker(
                "Future range", note: Text("The past 2 weeks are always included."),
                selection: $model.options.weeksAhead, current: length(model.options.weeksAhead)
            ) {
                ForEach(model.weeks, id: \.self) { weeks in
                    length(weeks).tag(weeks)
                }
            }
            Toggle("All-day events", isOn: $model.options.includesAllDay)
            Toggle("Events shown as free", isOn: $model.options.includesFree)
            Toggle("Unanswered invitations", isOn: $model.options.includesUnanswered)
        } header: {
            Text("Events to copy")
        } footer: {
            Text("Declined and canceled events are never copied.")
        }
    }

    private func length(_ weeks: UInt32) -> Text {
        Text("^[\(Int(weeks)) week](inflect: true)")
    }
}

private struct CopiesSection: View {
    @Bindable var model: MirroringEditorModel

    var body: some View {
        Section {
            ChoicePills(
                label: "Copy title", selection: $model.usesOriginalTitle,
                choices: [
                    .init(value: false, title: String(localized: "Fixed title")),
                    .init(value: true, title: String(localized: "Original title")),
                ])
            if !model.usesOriginalTitle {
                LabeledTextField("Title", text: $model.titleText, prompt: Text("Busy"))
            }
            Toggle("Location", isOn: $model.options.includesLocation)
            Toggle("Notes", isOn: $model.options.includesNotes)
        } header: {
            Text("Copied details")
        } footer: {
            Text("Guests, video calls, and attachments are never copied.")
        }
    }
}

#if DEBUG
    #Preview("New mirroring rule") {
        @Previewable @State var model = MirroringEditorModel(
            nil, others: [], engine: EngineClient { SampleEngine() })
        MirroringEditorSheet(
            model: model, calendars: (try? SampleEngine().calendars()) ?? [],
            destinations: ["work", "home", "family", "training"], canSync: true
        ) { _, _ in }
        .dazeSheet()
    }
#endif
