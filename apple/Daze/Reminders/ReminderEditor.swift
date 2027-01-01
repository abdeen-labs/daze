import DazeFFI
import SwiftUI

/// Editor container for creating or updating a reminder.
struct ReminderEditorForm: View {
    @Environment(AppModel.self) private var model

    let form: ReminderForm

    var body: some View {
        @Bindable var reminders = model.reminders
        Group {
            #if os(macOS)
                ReminderEditorCard(form: form, save: save)
            #else
                PhoneReminderEditor(form: form, save: save)
            #endif
        }
        .environment(\.locale, form.context.calendar.locale ?? .current)
        .question(
            form.isNew ? "Discard this reminder?" : "Discard your changes?",
            isPresented: $reminders.asksToDiscard
        ) {
            CommandButton("Discard", role: .destructive) { model.reminders.form = nil }
            CommandButton("Keep editing", role: .cancel) {}
        }
    }

    private func save() {
        Task {
            await model.reminders.save()
            let problem = [ReminderForm.Field.form, .due, .repeats, .link].lazy
                .compactMap(form.problem(in:)).first
            if let problem { AccessibilityNotification.Announcement(problem).post() }
        }
    }
}

private struct ReminderFields: View {
    @Bindable var form: ReminderForm

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Editor.sectionSpacing) {
            if let problem = form.problem(in: .form) {
                ProblemText(problem).showsProblem(of: ReminderForm.Field.form)
            }
            #if os(macOS)
                ReminderPills(form: form)
            #else
                ReminderRows(form: form)
            #endif
            ExtraRow(icon: .notes) {
                TextField("Notes", text: $form.notes, prompt: Text("Notes"), axis: .vertical)
                    .lineLimit(2...10)
                    .fieldSurface("Notes")
            }
            ExtraRow(icon: .link) {
                VStack(alignment: .leading, spacing: Theme.Space.s) {
                    TextField("Link", text: $form.link, prompt: Text(verbatim: "https://example.com"))
                        .webAddressEntry()
                        .fieldSurface("Link", isInvalid: form.problem(in: .link) != nil)
                    if let problem = form.problem(in: .link) {
                        ProblemText(problem)
                    } else if !form.link.isEmpty {
                        FormNote("The Reminders app doesn’t show links added in other apps.")
                    }
                }
                .showsProblem(of: ReminderForm.Field.link)
            }
        }
    }
}

extension ReminderForm {
    fileprivate static let priorities: [ReminderPriorityView] = [.none, .low, .medium, .high]

    /// Defaults to the next whole hour for today, or 9:00 AM for other days.
    fileprivate func suggestedMinute(at clock: SystemClock) -> Int {
        guard day == nil || day == clock.today else { return 9 * 60 }
        return min(clock.minuteOfToday(at: .now) / 60 + 1, 23) * 60
    }
}

#if os(macOS)
    /// Due date, repeat rule, list, and priority as titled groups of pills.
    private struct ReminderPills: View {
        @Environment(AppModel.self) private var model

        @Bindable var form: ReminderForm

        var body: some View {
            due.showsProblem(of: ReminderForm.Field.due)
            if form.due != nil {
                RepeatFields(form: form).showsProblem(of: ReminderForm.Field.repeats)
            }
            EditorSection("List") {
                if form.lists.count <= Theme.Editor.mostPills {
                    ChoicePills(
                        label: "List", selection: $form.listID,
                        choices: form.lists.map {
                            .init(value: $0.id, title: $0.title, hex: $0.color)
                        })
                } else {
                    ChoiceMenu(
                        "List", selection: $form.listID, current: Text(form.list?.title ?? ""),
                        hex: form.list?.color
                    ) {
                        ReminderListChoices(lists: form.lists)
                    }
                }
            }
            EditorSection("Priority") {
                ChoicePills(
                    label: "Priority", selection: $form.priority,
                    choices: ReminderForm.priorities.map { .init(value: $0, title: $0.label) })
            }
        }

        private var due: some View {
            EditorSection("Due") {
                WrappingLine(spacing: Theme.Space.s) {
                    if let day = form.day {
                        DateButton(
                            label: "Date", day: Binding { day } set: { form.setDay($0) },
                            context: form.context, today: model.clock.today, isShort: false)
                        if let minute = form.minute {
                            TimeButton(
                                label: "Time", minute: minute, context: form.context,
                                change: form.setMinute)
                            Button("Remove time", icon: .close) {
                                Theme.Motion.run { form.setMinute(nil) }
                            }
                            .buttonStyle(.dazeIcon)
                            .labelStyle(.dazeIconOnly)
                            .help("Remove time")
                        } else {
                            Button("Add time", icon: .clock) {
                                Theme.Motion.run {
                                    form.setMinute(form.suggestedMinute(at: model.clock))
                                }
                            }
                            .buttonStyle(PillStyle(height: Theme.Control.height))
                        }
                        Button("No due date") { Theme.Motion.run { form.setDay(nil) } }
                            .buttonStyle(PillStyle(height: Theme.Control.height))
                    } else {
                        Button("Add due date", icon: .calendar) {
                            Theme.Motion.run { form.setDay(model.clock.today) }
                        }
                        .buttonStyle(PillStyle(height: Theme.Control.height))
                    }
                }
                if let problem = form.problem(in: .due) { ProblemText(problem) }
            }
        }
    }
#else
    /// Due date, repeat rule, list, and priority, each on one line.
    private struct ReminderRows: View {
        @Environment(AppModel.self) private var model

        @Bindable var form: ReminderForm

        var body: some View {
            EditorRows {
                VStack(alignment: .leading, spacing: Theme.Space.s) {
                    date
                    if let problem = form.problem(in: .due) { ProblemText(problem) }
                }
                .showsProblem(of: ReminderForm.Field.due)
                time
                if form.due != nil {
                    RepeatRow(form: form).showsProblem(of: ReminderForm.Field.repeats)
                }
                ChoiceMenu(
                    "List", selection: $form.listID, current: Text(form.list?.title ?? ""),
                    hex: form.list?.color, isRow: true
                ) {
                    ReminderListChoices(lists: form.lists)
                }
                ChoiceMenu(
                    "Priority", selection: $form.priority, current: Text(form.priority.label),
                    isRow: true
                ) {
                    ForEach(ReminderForm.priorities, id: \.self) { Text($0.label).tag($0) }
                }
            }
        }

        private var date: some View {
            OptionalValueRow(
                "Date", isOn: Binding { form.day != nil } set: { isOn in
                    form.setDay(isOn ? model.clock.today : nil)
                }
            ) {
                if let day = form.day {
                    DateButton(
                        label: "Due date", day: Binding { day } set: { form.setDay($0) },
                        context: form.context, today: model.clock.today, isShort: true)
                }
            }
        }

        private var time: some View {
            OptionalValueRow(
                "Time", isOn: Binding { form.minute != nil } set: { isOn in
                    form.setMinute(isOn ? form.suggestedMinute(at: model.clock) : nil)
                }
            ) {
                if let minute = form.minute {
                    TimeButton(
                        label: "Due time", minute: minute, context: form.context,
                        change: form.setMinute)
                }
            }
        }
    }

    /// Row with a switch, and a control for the value beside it while it is on.
    private struct OptionalValueRow<Value: View>: View {
        let label: LocalizedStringKey
        @Binding var isOn: Bool
        @ViewBuilder let value: Value

        init(
            _ label: LocalizedStringKey, isOn: Binding<Bool>, @ViewBuilder value: () -> Value
        ) {
            self.label = label
            _isOn = isOn
            self.value = value()
        }

        var body: some View {
            LabeledContent {
                HStack(spacing: Theme.Space.l) {
                    value
                    Toggle(label, isOn: $isOn).toggleStyle(.dazeBareSwitch)
                }
            } label: {
                // The switch has the label for VoiceOver.
                Text(label).accessibilityHidden(true)
            }
            // While off, the whole line turns it on, as with Daze's other switches.
            .contentShape(.rect)
            .gesture(
                TapGesture().onEnded { Theme.Motion.run { isOn = true } }, isEnabled: !isOn)
        }
    }
#endif

/// Picker options for reminder lists, grouped by account when multiple accounts exist.
struct ReminderListChoices: View {
    let lists: [ReminderListView]

    var body: some View {
        let groups = ReminderListGroup.groups(of: lists)
        ForEach(groups) { group in
            Section {
                ForEach(group.lists, id: \.id) { list in
                    HStack(spacing: Theme.Space.m) {
                        CalendarDot(hex: list.color)
                        Text(list.title)
                    }
                    .tag(list.id)
                }
            } header: {
                if groups.count > 1 { Text(group.title) }
            }
        }
    }
}

/// Reminder lists belonging to a single account, preserving engine order.
nonisolated struct ReminderListGroup: Identifiable {
    let id: String
    let title: String
    var lists: [ReminderListView]

    static func groups(of lists: [ReminderListView]) -> [ReminderListGroup] {
        var groups: [ReminderListGroup] = []
        for list in lists {
            if let index = groups.firstIndex(where: { $0.id == list.accountId }) {
                groups[index].lists.append(list)
            } else {
                groups.append(.init(id: list.accountId, title: list.account, lists: [list]))
            }
        }
        return groups
    }
}

#if os(macOS)
    private struct ReminderEditorCard: View {
        @Environment(AppModel.self) private var model

        @Bindable var form: ReminderForm
        let save: () -> Void

        var body: some View {
            VStack(spacing: 0) {
                EditorTitleField(
                    title: $form.title, prompt: "Reminder title", font: Theme.Typeface.editorTitle,
                    isFocusedAtFirst: true)
                    .padding(.horizontal, Theme.Editor.padding)
                    .padding(.top, Theme.Editor.padding - 3)
                    .padding(.bottom, Theme.Space.l)
                FittingScroll {
                    ReminderFields(form: form)
                        .padding(.horizontal, Theme.Editor.padding)
                        .padding(.bottom, Theme.Space.s)
                }
                .reveals(form.reveal)
                .disabled(form.isSaving)
                HStack(spacing: Theme.Space.s) {
                    Spacer(minLength: 0)
                    if form.isSaving {
                        ProgressView().controlSize(.small).accessibilityLabel("Saving")
                    }
                    Button("Cancel", role: .cancel) { model.reminders.cancelEditing() }
                        .buttonStyle(.dazeQuiet)
                    Button(form.isNew ? "Add reminder" : "Save", action: save)
                        .keyboardShortcut(.return, modifiers: .command)
                        .buttonStyle(.dazePrimary)
                        .disabled(!form.canSave)
                        .help("Save reminder (⌘Return)")
                }
                .disabled(form.isSaving)
                .padding(Theme.Editor.padding)
                .padding(.top, -Theme.Space.s)
            }
            .frame(width: Theme.Editor.width)
        }
    }

    /// Modal overlay presenting the reminder editor on macOS.
    struct ReminderEditorLayer: View {
        @Environment(AppModel.self) private var model

        var body: some View {
            let form = model.reminders.form
            ZStack {
                if let form {
                    // Clicking outside the editor cancels editing.
                    Rectangle()
                        .fill(.black.opacity(0.3))
                        .onTapGesture { model.reminders.cancelEditing() }
                        .accessibilityHidden(true)
                        .transition(.opacity)
                    FloatingPlace(anchor: .zero, placement: .center) {
                        ReminderEditorForm(form: form)
                            .background(.dazeCard)
                            .floatingCard(cornerRadius: Theme.Radius.window)
                            .id(ObjectIdentifier(form))
                    }
                    .accessibilityAddTraits(.isModal)
                    .transition(.card(from: .center))
                }
            }
            .animation(Theme.Motion.appear, value: form.map(ObjectIdentifier.init))
            .onKeyPress(.escape) {
                model.reminders.cancelEditing()
                return .handled
            }
        }
    }
#else
    /// iOS sheet presenting the reminder editor, retaining the last form during dismissal.
    struct ReminderEditorSheet: View {
        @Environment(AppModel.self) private var model
        @State private var kept: ReminderForm?

        var body: some View {
            if let form = model.reminders.form ?? kept {
                ReminderEditorForm(form: form)
                    .onAppear { kept = form }
                    .interactiveDismissDisabled(form.isChanged || form.isSaving)
            }
        }
    }

    private struct PhoneReminderEditor: View {
        @Environment(AppModel.self) private var model

        @Bindable var form: ReminderForm
        let save: () -> Void

        var body: some View {
            VStack(spacing: 0) {
                HStack {
                    Button("Cancel", icon: .close) { model.reminders.cancelEditing() }
                        .buttonStyle(DazeButtonStyle(kind: .secondary, isIcon: true))
                    Spacer()
                    if form.isSaving { ProgressView().accessibilityLabel("Saving") }
                    Button(form.isNew ? "Add reminder" : "Save") {
                        endTyping()
                        save()
                    }
                    .buttonStyle(.dazePrimary)
                    .disabled(!form.canSave)
                }
                .disabled(form.isSaving)
                .padding(.horizontal, Theme.Phone.margin)
                .padding(.vertical, Theme.Space.l)
                ScrollView {
                    VStack(alignment: .leading, spacing: 20) {
                        EditorTitleField(
                            title: $form.title, prompt: "Reminder title",
                            font: Theme.Typeface.phoneTitle, isFocusedAtFirst: form.isNew)
                        ReminderFields(form: form)
                    }
                    .padding(.horizontal, Theme.Phone.margin)
                    .padding(.bottom, Theme.Space.l)
                    .frame(maxWidth: 640)
                    .frame(maxWidth: .infinity)
                }
                .fadesFormEdges()
                .reveals(form.reveal)
                .disabled(form.isSaving)
            }
            .closesKeyboard()
            .background(.dazeWindow)
        }
    }
#endif

extension View {
    /// Presents a confirmation dialog before deleting a reminder; attach once at the root view.
    func reminderDeletion(_ model: AppModel) -> some View {
        question(
            { Text("Delete “\($0.displayTitle)”?") },
            presenting: Binding {
                model.reminders.toDelete
            } set: {
                model.reminders.toDelete = $0
            }
        ) { reminder in
            CommandButton("Delete", role: .destructive) {
                Task { await model.reminders.delete(reminder) }
            }
            CommandButton("Cancel", role: .cancel) {}
        } message: {
            $0.repeats
                ? Text("Deletes all future occurrences. This can’t be undone.")
                : Text("This can’t be undone.")
        }
    }
}
