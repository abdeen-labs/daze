import DazeFFI
import SwiftUI

/// The event editor, shown as a sheet on the main window.
struct EventEditorView: View {
    @Environment(AppModel.self) private var model

    let request: EditorRequest

    var body: some View {
        // The form is made once, when the sheet opens. Calendars that change later don't
        // disturb what the person is typing.
        EventEditorForm(
            form: EventForm(
                draft: request.draft, existing: request.existing,
                isRecurring: request.isRecurring, calendars: model.calendars, context: model.clock.context))
    }
}

struct EventEditorForm: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var form: EventForm
    @State private var prompter = EditScopePrompter()
    @State private var asksToDiscard = false

    init(form: EventForm) {
        _form = State(initialValue: form)
    }

    var body: some View {
        if form.isReadOnly {
            ReadOnlyNotice { dismiss() }
        } else {
            fields
                .editScopePrompt(prompter)
            .background {
                // On its own view, so it doesn't compete with the scope question.
                Color.clear.confirmationDialog(
                    form.isNew ? "Discard this event?" : "Discard your changes?",
                    isPresented: $asksToDiscard
                ) {
                    Button("Discard", role: .destructive) { dismiss() }
                    Button("Keep Editing", role: .cancel) {}
                } message: {
                    Text("What you entered won’t be saved.")
                }
            }
            .task {
                let settings = try? await model.engine.run { try $0.appSettings() }
                if let settings { form.defaultMinutes = Int(settings.defaultEventMinutes) }
            }
        }
    }

    #if os(macOS)
        private var fields: some View {
            VStack(spacing: 0) {
                EventFields(form: form)
                    .disabled(form.isSaving)
                Rectangle().fill(.gridEdge).frame(height: Theme.Space.hairline)
                EditorActions(
                    isNew: form.isNew, isSaving: form.isSaving, cancel: cancel,
                    save: { Task { await save() } })
            }
            .frame(width: Theme.Editor.width)
            .navigationTitle(form.isNew ? "New Event" : "Edit Event")
        }
    #else
        private var fields: some View {
            NavigationStack {
                EventFields(form: form)
                    .disabled(form.isSaving)
                    .navigationTitle(form.isNew ? "New Event" : "Edit Event")
                    .navigationBarTitleDisplayMode(.inline)
                    .keepsBarButtons()
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Cancel", role: .cancel, action: cancel)
                                .disabled(form.isSaving)
                        }
                        ToolbarItem(placement: .confirmationAction) {
                            if form.isSaving {
                                ProgressView().accessibilityLabel("Saving")
                            } else {
                                Button(form.isNew ? "Add" : "Save") { Task { await save() } }
                            }
                        }
                    }
            }
            // A swipe would throw away what was typed without asking.
            .interactiveDismissDisabled(form.isChanged || form.isSaving)
        }
    #endif

    private func cancel() {
        if form.isChanged { asksToDiscard = true } else { dismiss() }
    }

    private func save() async {
        guard !form.isSaving else { return }
        if !form.isNew, !form.isChanged {
            dismiss()
            return
        }
        if let field = form.checkForSaving() {
            announceProblem(in: field)
            return
        }
        let title = form.title.isEmpty ? String(localized: "Untitled") : form.title
        guard
            let scope = await prompter.scope(
                for: .save, title: title, isRecurring: form.isRecurring, scopes: form.scopes)
        else { return }
        let (draft, extras) = (form.draft, form.extras)
        form.beginSaving()
        do {
            _ = try await model.engine.run {
                extras == EventExtras()
                    ? try $0.saveEvent(draft: draft, scope: scope)
                    : try $0.saveEventWithExtras(draft: draft, extras: extras, scope: scope)
            }
            dismiss()
        } catch {
            form.saveFailed(error, scope: scope)
            [.form, .time, .repeats, .url, .alerts, .guests].forEach(announceProblem)
        }
    }

    private func announceProblem(in field: EventForm.Field) {
        guard let problem = form.problem(in: field) else { return }
        AccessibilityNotification.Announcement(problem).post()
    }
}

#if os(macOS)
    private struct EditorActions: View {
        let isNew: Bool
        let isSaving: Bool
        let cancel: () -> Void
        let save: () -> Void

        var body: some View {
            HStack(spacing: Theme.Space.m) {
                Spacer()
                if isSaving {
                    ProgressView()
                        .controlSize(.small)
                        .accessibilityLabel("Saving")
                }
                Button("Cancel", role: .cancel, action: cancel)
                    .buttonStyle(.dazeSecondary)
                    .keyboardShortcut(.cancelAction)
                Button(isNew ? "Add Event" : "Save", action: save)
                    .keyboardShortcut(.return, modifiers: .command)
                    .buttonStyle(.dazePrimary)
                    .help("Save the event (⌘Return)")
            }
            .disabled(isSaving)
            .padding(.horizontal, Theme.Editor.margin)
            .padding(.vertical, Theme.Space.l)
        }
    }
#endif

/// Read-only events don't reach the editor. This is in case one ever does.
private struct ReadOnlyNotice: View {
    let close: () -> Void

    var body: some View {
        VStack(spacing: Theme.Space.l) {
            Text("This event can’t be edited.")
                .font(.headline)
            Text("Its calendar is read-only.")
                .foregroundStyle(.secondary)
            Button("Close", action: close)
                    .buttonStyle(.dazeSecondary)
                .keyboardShortcut(.cancelAction)
        }
        .padding(Theme.Space.xxl)
        #if os(macOS)
            .frame(width: Theme.Detail.width)
        #endif
    }
}

#if DEBUG
    #Preview("New Event") {
        EventEditorView(request: .preview { _ in })
            .sampleModel()
    }

    #Preview("Custom Repeat") {
        EventEditorView(
            request: .preview {
                $0.title = "Book club"
                $0.repeat = .rule(
                    rule: RepeatRuleView(
                        frequency: .weekly, interval: 2, weekdays: [.tuesday, .thursday],
                        monthly: .dayOfMonth, end: .count(occurrences: 12)))
                $0.alerts = [.before(minutes: 60), .before(minutes: 15)]
            })
            .sampleModel()
    }

    extension EditorRequest {
        static func preview(_ change: (inout EventDraft) -> Void) -> EditorRequest {
            let start = LocalDateTime(year: 2027, month: 1, day: 26, hour: 9, minute: 0)
            var end = start
            end.hour = 10
            var draft = EventDraft(
                eventId: nil, key: nil, calendarId: "work", title: "", notes: nil,
                location: nil, url: nil,
                time: .timed(
                    start: start, startZone: "America/New_York", end: end,
                    endZone: "America/New_York"),
                repeat: .none, alerts: nil, availability: .busy, color: nil, visibility: nil)
            change(&draft)
            return EditorRequest(draft: draft)
        }
    }
#endif
