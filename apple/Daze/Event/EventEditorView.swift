import DazeFFI
import SwiftUI

/// Root event editor container: macOS floating overlay or iOS full-screen sheet.
struct EventEditorForm: View {
    @Environment(AppModel.self) private var model
    @State private var prompter = EditPrompter()
    @State private var others: [OccurrenceView] = []

    let form: EventForm

    var body: some View {
        @Bindable var model = model
        Group {
            if form.isReadOnly {
                ReadOnlyNotice { model.editorRequest = nil }
            } else {
                #if os(macOS)
                    if model.editorIsLarge {
                        LargeEditor(form: form, others: others, save: startSaving)
                    } else {
                        EditorCard(form: form, others: others, save: startSaving)
                    }
                #else
                    PhoneEditor(form: form, others: others, save: startSaving)
                #endif
            }
        }
        .environment(\.locale, form.context.calendar.locale ?? .current)
        .editPrompt(prompter)
        .question(
            form.isNew ? "Discard this event?" : "Discard your changes?",
            isPresented: $model.asksToDiscard
        ) {
            CommandButton("Discard", role: .destructive) {
                Theme.Motion.run(Theme.Motion.leave) { model.editorRequest = nil }
            }
            CommandButton("Keep editing", role: .cancel) {}
        }
        .task {
            let settings = try? await model.engine.run { try $0.appSettings() }
            if let settings { form.defaultMinutes = Int(settings.defaultEventMinutes) }
        }
        .task(id: form.startDay) { await loadDay() }
    }

    /// Loads non-declined peer occurrences on the event's start day in the event's time zone.
    private func loadDay() async {
        let day = form.startDay
        let instants = form.clock.instants(in: day..<day + 1)
        let loaded = try? await model.engine.run {
            try $0.occurrences(startMs: instants.lowerBound, endMs: instants.upperBound)
        }
        guard !Task.isCancelled, let loaded else { return }
        let own = form.original
        others = loaded.filter {
            $0.treatment != .declined && !($0.eventId == own.eventId && $0.key == own.key)
        }
    }

    private func startSaving() { Task { await save() } }

    private func save() async {
        guard !form.isSaving else { return }
        if !form.isNew, !form.isChanged {
            model.editorRequest = nil
            return
        }
        let invalid = Theme.Motion.run { form.checkForSaving() }
        if let field = invalid {
            announceProblem(in: field)
            return
        }
        let title = form.title.isEmpty ? String(localized: "Untitled") : form.title
        let (draft, extras) = (form.draft, form.extras)
        var scope: EditScope?
        do {
            let approval = try await prompter.approval(
                for: .save, title: title, isRecurring: form.isRecurring, scopes: form.scopes
            ) { chosen in
                scope = chosen
                return try await model.engine.run {
                    try $0.saveNotice(draft: draft, extras: extras, scope: chosen)
                }
            }
            guard let approval else { return }
            form.beginSaving()
            let reloads = model.reloads
            _ = try await model.engine.run {
                var extras = extras
                extras.notifyGuests = approval.notifiesGuests
                return extras == EventExtras()
                    ? try $0.saveEvent(draft: draft, scope: approval.scope)
                    : try $0.saveEventWithExtras(
                        draft: draft, extras: extras, scope: approval.scope)
            }
            await model.reloaded(since: reloads)
            model.editorRequest = nil
        } catch {
            Theme.Motion.run { form.saveFailed(error, scope: scope) }
            [.form, .time, .repeats, .url, .alerts, .guests, .attachments].forEach(announceProblem)
        }
    }

    private func announceProblem(in field: EventForm.Field) {
        guard let problem = form.problem(in: field) else { return }
        AccessibilityNotification.Announcement(problem).post()
    }
}

/// Multiline-wrapping title input field, for the event and the reminder editor.
struct EditorTitleField: View {
    @FocusState private var isFocused: Bool

    @Binding var title: String
    let prompt: LocalizedStringKey
    let font: Font
    let isFocusedAtFirst: Bool

    var body: some View {
        TextField(
            "Title", text: $title, prompt: Text(prompt).foregroundStyle(.dazeFaint),
            axis: .vertical)
            .textFieldStyle(.plain)
            .labelsHidden()
            .lineLimit(1...3)
            .font(font)
            .focused($isFocused)
            .accessibilityLabel("Title")
            // Strip newlines since titles are single-paragraph.
            .onChange(of: title) {
                if title.contains("\n") { title = title.replacing("\n", with: "") }
            }
            .onAppear { isFocused = isFocusedAtFirst }
    }
}

private struct TitleField: View {
    @Bindable var form: EventForm
    let font: Font

    var body: some View {
        EditorTitleField(
            title: $form.title, prompt: "Event title", font: font, isFocusedAtFirst: isFocusedAtFirst)
    }

    private var isFocusedAtFirst: Bool {
        #if os(macOS)
            true
        #else
            // Auto-focus only for new events on iOS so the keyboard doesn't obscure existing details.
            form.isNew
        #endif
    }
}

#if os(macOS)
    /// Preference key reporting the edited event's bounds for side-card anchoring.
    struct EditorAnchorKey: PreferenceKey {
        static var defaultValue: Anchor<CGRect>? { nil }
        static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) {
            value = value ?? nextValue()
        }
    }

    /// macOS window overlay presenting the event editor beside its anchor or centered when expanded.
    struct EditorLayer: View {
        @Environment(AppModel.self) private var model

        let anchor: Anchor<CGRect>?

        var body: some View {
            let form = model.editorForm
            let isLarge = model.editorIsLarge
            GeometryReader { proxy in
                let source = anchor.map { proxy[$0] } ?? .zero
                let placement: FloatingPlacement = isLarge || anchor == nil ? .center : .side
                ZStack {
                    if let form {
                        // Clicking outside the editor cancels editing.
                        Rectangle()
                            .fill(.black.opacity(isLarge ? 0.3 : 0.0001))
                            .onTapGesture { model.cancelEditing() }
                            .accessibilityHidden(true)
                            .transition(.opacity)
                        FloatingPlace(anchor: source, placement: placement) {
                            EventEditorForm(form: form)
                                .background(.dazeCard)
                                .floatingCard(cornerRadius: Theme.Radius.window)
                                .id(ObjectIdentifier(form))
                        }
                        .accessibilityAddTraits(.isModal)
                        .transition(.card(from: placement.source(anchor: source, in: proxy.size)))
                    }
                }
                .animation(Theme.Motion.appear, value: form.map(ObjectIdentifier.init))
                .motion(Theme.Motion.slide, value: isLarge)
                .motion(Theme.Motion.slide, value: form?.gridSpan(in: model.clock.context))
            }
            .onKeyPress(.escape) {
                model.cancelEditing()
                return .handled
            }
            // Navigate the calendar when the user moves the event to an off-screen date.
            .onChange(of: form?.startDay) { _, day in
                if let day, !model.visibleDays.contains(day) { model.go(to: day) }
            }
        }
    }

    private struct EditorCard: View {
        @Environment(AppModel.self) private var model
        let form: EventForm
        let others: [OccurrenceView]
        let save: () -> Void

        var body: some View {
            VStack(spacing: 0) {
                HStack(alignment: .top, spacing: Theme.Space.m) {
                    TitleField(form: form, font: Theme.Typeface.editorTitle)
                    Button("Enlarge", icon: .grow) { model.editorIsLarge = true }
                        .buttonStyle(.dazeIcon)
                        .help("Expand editor")
                        .padding(.trailing, -8)
                }
                .padding(.horizontal, Theme.Editor.padding)
                .padding(.top, Theme.Editor.padding - 3)
                .padding(.bottom, Theme.Space.l)
                FittingScroll { EditorContent(form: form, others: others) }
                    .reveals(form.reveal)
                    .disabled(form.isSaving)
                EditorActions(form: form, save: save)
                    .padding(Theme.Editor.padding)
                    .padding(.top, -Theme.Space.s)
            }
            .frame(width: Theme.Editor.width)
        }
    }

    /// Expanded macOS editor layout with the form beside a live day schedule.
    private struct LargeEditor: View {
        @Environment(AppModel.self) private var model
        let form: EventForm
        let others: [OccurrenceView]
        let save: () -> Void

        var body: some View {
            HStack(spacing: 0) {
                VStack(spacing: 0) {
                    TitleField(form: form, font: Theme.Typeface.largeEditorTitle)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, Theme.Editor.largePadding)
                        .padding(.top, Theme.Editor.largePadding - 4)
                        .padding(.bottom, Theme.Space.l)
                    ScrollView {
                        EditorContent(
                            form: form, others: others, padding: Theme.Editor.largePadding)
                    }
                    .scrollBounceBehavior(.basedOnSize)
                    .fadesScrollEdges()
                    .reveals(form.reveal)
                    .disabled(form.isSaving)
                    EditorActions(form: form, save: save)
                        .padding(.horizontal, Theme.Editor.largePadding)
                        .padding(.vertical, Theme.Editor.padding)
                }
                DaySchedule(form: form, others: others) { model.editorIsLarge = false }
                    .frame(width: Theme.Editor.scheduleWidth)
                    .background(.dazeToday)
            }
            .frame(
                minWidth: 700, idealWidth: Theme.Editor.largeSize.width,
                maxWidth: Theme.Editor.largeSize.width, minHeight: 420,
                idealHeight: Theme.Editor.largeSize.height,
                maxHeight: Theme.Editor.largeSize.height)
        }
    }

    private struct EditorContent: View {
        let form: EventForm
        let others: [OccurrenceView]
        var padding = Theme.Editor.padding

        var body: some View {
            VStack(alignment: .leading, spacing: Theme.Editor.sectionSpacing) {
                if let problem = form.problem(in: .form) {
                    ProblemText(problem).showsProblem(of: EventForm.Field.form)
                }
                EditorFields(form: form, others: others)
            }
            .padding(.horizontal, padding)
            .padding(.bottom, Theme.Space.s)
        }
    }

    private struct EditorActions: View {
        @Environment(AppModel.self) private var model

        let form: EventForm
        let save: () -> Void

        var body: some View {
            HStack(spacing: Theme.Space.s) {
                Spacer(minLength: 0)
                if form.isSaving { ProgressView().controlSize(.small).accessibilityLabel("Saving") }
                Button("Cancel", role: .cancel) { model.cancelEditing() }
                    .buttonStyle(.dazeQuiet)
                Button(form.isNew ? "Add event" : "Save", action: save)
                    .keyboardShortcut(.return, modifiers: .command)
                    .buttonStyle(.dazePrimary)
                    .help("Save event (⌘Return)")
            }
            .disabled(form.isSaving)
        }
    }

    /// Single-day schedule preview beside the expanded editor; clicking moves the event's start time.
    private struct DaySchedule: View {
        @Environment(AppModel.self) private var model
        @State private var position = ScrollPosition()

        let form: EventForm
        let others: [OccurrenceView]
        let shrink: () -> Void

        var body: some View {
            let context = form.clock
            let day = form.startDay
            let days = day..<day + 1
            let hourHeight = Theme.Editor.scheduleHour
            let bars = others.filter { LayoutItem($0, in: context).isBar }
            let isToday = day == model.clock.today && form.clock.calendar.timeZone == model.clock.context.calendar.timeZone
            VStack(alignment: .leading, spacing: 0) {
                HStack {
                    Text(context.format(day, context.style.weekday(.wide).month(.wide).day()))
                        .font(Theme.Typeface.openTitle)
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                        .accessibilityAddTraits(.isHeader)
                    Spacer(minLength: 0)
                    Button("Shrink", icon: .shrink, action: shrink)
                        .buttonStyle(.dazeIcon)
                        .help("Collapse editor")
                }
                .padding(.leading, Theme.Editor.padding)
                .padding(.trailing, Theme.Space.l)
                .padding(.vertical, 18)
                if form.barDays(in: context) != nil || !bars.isEmpty {
                    VStack(spacing: Theme.Space.xs) {
                        if form.barDays(in: context) != nil {
                            chip(form.displayTitle, form.hex, .normal)
                        }
                        ForEach(bars.prefix(3), id: \.id) {
                            chip($0.displayTitle, $0.color, $0.treatment, isBirthday: $0.isBirthday)
                        }
                    }
                    .padding(.horizontal, Theme.Space.l)
                    .padding(.bottom, Theme.Space.m)
                }
                ScrollView {
                    HStack(alignment: .top, spacing: 0) {
                        HourLabels(hourHeight: hourHeight, showsNow: isToday)
                            .frame(width: Theme.Grid.labelWidth)
                        TimeGridLayout(days: days, hourHeight: hourHeight) {
                            Color.clear
                                .contentShape(.rect)
                                .onTapGesture { move(toMinute: $0.y / hourHeight * 60) }
                                .timeGridSlot(.column(days.lowerBound))
                            if isToday { NowLine(hourHeight: hourHeight).timeGridSlot(.column(days.lowerBound)) }
                            blocks(days, hourHeight, context)
                        }
                    }
                    .padding(.trailing, Theme.Space.m)
                }
                .scrollPosition($position)
                .fadesScrollEdges()
                .accessibilityHidden(true)
            }
            .onAppear {
                let first = form.isAllDay ? 9 * 60 : form.start.minuteOfDay
                position.scrollTo(y: CGFloat(max(0, first - 120)) / 60 * hourHeight)
            }
        }

        private func chip(
            _ title: String, _ hex: String, _ treatment: EventTreatment, isBirthday: Bool = false
        ) -> some View {
            EventChip(
                title: title, hex: hex, treatment: treatment, time: nil, isBar: true,
                isSelected: false, isBirthday: isBirthday)
                .frame(height: Theme.Grid.bar)
        }

        @ViewBuilder private func blocks(
            _ days: Range<Day>, _ hourHeight: CGFloat, _ context: DateContext
        ) -> some View {
            let geometry = TimeGridGeometry(days: days, width: 0, hourHeight: hourHeight)
            ForEach(GridBlock.blocks(of: others, on: days, hourHeight: hourHeight, in: context)) { block in
                let piece = block.placed.piece
                EventBlock(
                    title: block.occurrence.displayTitle, hex: block.occurrence.color,
                    treatment: block.occurrence.treatment, time: block.time,
                    location: block.occurrence.location, isSelected: false,
                    height: geometry.blockHeight(of: piece),
                    continuesBefore: piece.continuesBefore, continuesAfter: piece.continuesAfter)
                    .allowsHitTesting(false)
                    .timeGridSlot(.block(block.placed))
            }
            EditedEventBlocks(form: form, days: days, hourHeight: hourHeight, context: context)
                .allowsHitTesting(false)
        }

        private func move(toMinute minute: Double) {
            guard !form.isAllDay else { return }
            form.setStart(WallTime(day: form.start.day, minuteOfDay: min(TimeDrag.snappedDown(minute), 1425)))
        }
    }
#else
    /// iOS full-screen editor sheet; retains the last form during dismissal animation.
    struct EventEditorSheet: View {
        @Environment(AppModel.self) private var model
        @State private var kept: EventForm?

        var body: some View {
            if let form = model.editorForm ?? kept {
                EventEditorForm(form: form)
                    .onAppear { kept = form }
                    // Block swipe-to-dismiss while dirty or saving to prevent accidental data loss.
                    .interactiveDismissDisabled(form.isChanged || form.isSaving)
            }
        }
    }

    private struct PhoneEditor: View {
        @Environment(AppModel.self) private var model

        let form: EventForm
        let others: [OccurrenceView]
        let save: () -> Void

        var body: some View {
            VStack(spacing: 0) {
                HStack {
                    Button("Cancel", icon: .close) { model.cancelEditing() }
                        .buttonStyle(DazeButtonStyle(kind: .secondary, isIcon: true))
                    Spacer()
                    if form.isSaving { ProgressView().accessibilityLabel("Saving") }
                    Button(form.isNew ? "Add event" : "Save") {
                        endTyping()
                        save()
                    }
                    .buttonStyle(.dazePrimary)
                }
                .disabled(form.isSaving)
                .padding(.horizontal, Theme.Phone.margin)
                .padding(.vertical, Theme.Space.l)
                ScrollView {
                    VStack(alignment: .leading, spacing: 20) {
                        if let problem = form.problem(in: .form) {
                            ProblemText(problem).showsProblem(of: EventForm.Field.form)
                        }
                        TitleField(form: form, font: Theme.Typeface.phoneTitle)
                        EditorFields(form: form, others: others)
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

/// Fallback view if a read-only event reaches the editor.
private struct ReadOnlyNotice: View {
    let close: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.m) {
            Text("This event can’t be edited").font(Theme.Typeface.page)
            Text("Its calendar is read-only.").foregroundStyle(.dazeMuted)
            Button("Close", action: close)
                .buttonStyle(.dazeSecondary)
                .padding(.top, Theme.Space.s)
        }
        .padding(Theme.Editor.padding)
        .frame(minWidth: 300, alignment: .leading)
    }
}

#if DEBUG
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
