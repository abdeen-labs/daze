#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Settings pane for managing MCP assistants, calendar/reminder visibility, activity, and port.
    struct AssistantsSettingsView: View {
        @Environment(AppModel.self) private var model
        @State private var assistants: AssistantsModel
        @State private var isAdding = false

        init(commands: SettingsCommands) {
            assistants = AssistantsModel(commands: commands)
        }

        var body: some View {
            Form {
                AccessSection(model: assistants)
                if let state = assistants.state, state.isEnabled || !state.assistants.isEmpty {
                    ConnectedSection(
                        assistants: state.assistants, model: assistants, add: { isAdding = true })
                    VisibleCalendarsSection(
                        calendars: model.calendars, hidden: Set(state.hiddenCalendarIds),
                        undecided: Set(state.undecidedCalendarIds), model: assistants)
                    let lists = model.reminders.lists.filter(\.isVisible)
                    if !lists.isEmpty {
                        SharedListsSection(
                            lists: lists, shared: Set(state.sharedReminderListIds),
                            model: assistants)
                    }
                    if !state.activity.isEmpty {
                        ActivitySection(calls: state.activity, model: assistants)
                    }
                    PortSection(port: state.port, model: assistants)
                }
            }
            .formStyle(.daze)
            .task { await assistants.keepLoading() }
            .sheet(isPresented: $isAdding) {
                AddAssistantSheet(model: AddAssistantModel(engine: model.engine))
                    .dazeSheet()
                    .onDisappear { Task { await assistants.load() } }
            }
        }
    }

    // MARK: - Enable toggle

    private struct AccessSection: View {
        let model: AssistantsModel

        var body: some View {
            Section {
                Toggle(
                    isOn: Binding(
                        get: { model.isEnabled.value },
                        set: { on in Task { await model.setEnabled(on) } })
                ) {
                    LabelWithNote(
                        "Enable assistants",
                        note: "For Claude and other apps that support the Model Context Protocol.")
                }
                .disabled(model.state == nil)
                if model.isUnreadable {
                    SettingsWarning(
                        message: Text("Couldn’t load assistant settings. Try reopening Daze."))
                }
                if let state = model.state { ListeningProblem(state: state, model: model) }
            } footer: {
                Text(
                    "Connected assistants can read event titles, times, locations, guests, and notes, and may send that data to their AI provider."
                )
            }
        }
    }

    /// Displays server startup or port-binding errors when assistants are enabled.
    private struct ListeningProblem: View {
        let state: AssistantsView
        let model: AssistantsModel

        var body: some View {
            switch state.status {
            case .portTaken:
                let other = AssistantsModel.port(after: state.port)
                TextWithActions {
                    VStack(alignment: .leading, spacing: Theme.Space.xs) {
                        SettingsWarning(
                            message: Text(
                                "Port \(Self.plain(state.port)) is in use by another app."
                            ))
                        if !state.assistants.isEmpty {
                            FormNote(
                                "Changing the port requires updating DAZE_MCP_PORT in each assistant’s configuration."
                            )
                        }
                    }
                } actions: {
                    Button("Try again") { Task { await model.tryAgain() } }
                        .buttonStyle(.dazeSmall)
                    Button("Use port \(Self.plain(other))") {
                        Task { await model.setPort(other) }
                    }
                    .buttonStyle(.dazeSmall)
                }
            case .failed:
                TextWithActions {
                    SettingsWarning(message: Text("Couldn’t start the assistant server."))
                } actions: {
                    Button("Try again") { Task { await model.tryAgain() } }
                        .buttonStyle(.dazeSmall)
                }
            case .unavailable, .off, .on:
                EmptyView()
            }
        }

        /// Formats port numbers without locale grouping separators.
        private static func plain(_ port: UInt16) -> String { String(port) }
    }

    // MARK: - Assistants

    private struct ConnectedSection: View {
        @State private var pendingRemoval: AssistantView?

        let assistants: [AssistantView]
        let model: AssistantsModel
        let add: () -> Void

        var body: some View {
            Section {
                ForEach(assistants, id: \.id) { assistant in
                    AssistantRow(assistant: assistant, model: model) {
                        pendingRemoval = assistant
                    }
                }
                // Attach the confirmation dialog to a single row; modifiers on a Section apply to every row.
                Button("Add assistant", icon: .plus, action: add)
                    .buttonStyle(.dazeSmall)
                    .question(
                        { Text("Remove “\($0.name)”?") }, presenting: $pendingRemoval
                    ) { assistant in
                        CommandButton("Remove", role: .destructive) {
                            Task { await model.remove(assistant.id) }
                        }
                        CommandButton("Cancel", role: .cancel) {}
                    } message: { _ in
                        Text("Revokes access immediately.")
                    }
            } header: {
                Text("Assistants")
            } footer: {
                if !assistants.isEmpty {
                    Text(
                        "Changes take effect immediately; some assistants require a restart."
                    )
                }
            }
        }
    }

    private struct AssistantRow: View {
        let assistant: AssistantView
        let model: AssistantsModel
        let remove: () -> Void

        var body: some View {
            WordsBetweenControls {
                VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                    Text(assistant.name).lineLimit(1).truncationMode(.middle)
                    FormNote(use)
                }
                .accessibilityElement(children: .combine)
            } leading: {
            } trailing: {
                ChoiceMenu(
                    "Access for \(assistant.name)",
                    selection: Binding(
                        get: { assistant.access },
                        set: { access in
                            Task { await model.setAccess(access, of: assistant.id) }
                        }),
                    current: Text(AssistantWording.name(of: assistant.access))
                ) {
                    ForEach([AssistantAccess.view, .edit], id: \.self) {
                        Text(AssistantWording.name(of: $0)).tag($0)
                    }
                }
                Button("Remove \(assistant.name)", icon: .trash, action: remove)
                    .buttonStyle(.dazeIcon)
                    .help("Remove")
            }
        }

        private var use: Text {
            if assistant.isConnected { return Text("Connected") }
            guard let last = assistant.lastUsedMs else { return Text("Never used") }
            return Text("Last used \(Date(ms: last), format: .relative(presentation: .named))")
        }
    }

    // MARK: - Calendars

    private struct VisibleCalendarsSection: View {
        let calendars: [CalendarView]
        let hidden: Set<String>
        let undecided: Set<String>
        let model: AssistantsModel

        var body: some View {
            Section {
                if !undecided.isEmpty {
                    SettingsWarning(
                        message: Text(
                            "A previously hidden iCloud calendar is missing. Unrecognized iCloud calendars remain hidden until confirmed below."
                        ))
                }
                ForEach(calendars, id: \.id) { calendar in
                    if undecided.contains(calendar.id) {
                        UndecidedCalendarRow(calendar: calendar, model: model)
                    } else {
                        VisibleCalendarRow(
                            calendar: calendar, isHidden: hidden.contains(calendar.id),
                            model: model)
                    }
                }
            } header: {
                Text("Visible calendars")
            } footer: {
                Text("New calendars are visible by default.")
            }
        }
    }

    private struct VisibleCalendarRow: View {
        @State private var isVisible: OptimisticValue<Bool>

        let calendar: CalendarView
        let isHidden: Bool
        let model: AssistantsModel

        init(calendar: CalendarView, isHidden: Bool, model: AssistantsModel) {
            isVisible = OptimisticValue(!isHidden)
            self.calendar = calendar
            self.isHidden = isHidden
            self.model = model
        }

        var body: some View {
            Toggle(
                isOn: Binding(
                    get: { isVisible.value },
                    set: { visible in
                        Task {
                            await isVisible.change(to: visible) {
                                await model.setHidden(!visible, calendar: calendar.id)
                            }
                        }
                    })
            ) {
                CalendarName(calendar: calendar)
            }
            .onChange(of: isHidden) { isVisible.receive(!isHidden) }
        }
    }

    private struct UndecidedCalendarRow: View {
        let calendar: CalendarView
        let model: AssistantsModel

        var body: some View {
            TextWithActions {
                VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                    CalendarName(calendar: calendar)
                    FormNote("Hidden until confirmed")
                }
            } actions: {
                Button("Keep hidden") { decide(hidden: true) }
                    .accessibilityLabel("Keep \(calendar.name) hidden")
                Button("Show") { decide(hidden: false) }
                    .accessibilityLabel("Show \(calendar.name)")
            }
            .buttonStyle(.dazeSmall)
        }

        private func decide(hidden: Bool) {
            Task { await model.setHidden(hidden, calendar: calendar.id) }
        }
    }

    private struct CalendarName: View {
        let calendar: CalendarView

        var body: some View {
            HStack(spacing: Theme.Space.m) {
                CalendarDot(hex: calendar.color)
                Text(calendar.name).lineLimit(1).truncationMode(.tail)
            }
        }
    }

    // MARK: - Reminders

    private struct SharedListsSection: View {
        let lists: [ReminderListView]
        let shared: Set<String>
        let model: AssistantsModel

        var body: some View {
            Section {
                ForEach(lists, id: \.id) { list in
                    SharedListRow(list: list, isShared: shared.contains(list.id), model: model)
                }
            } header: {
                Text("Visible reminder lists")
            } footer: {
                Text(
                    "Only enabled lists are visible. Assistants with edit access can add and complete reminders."
                )
            }
        }
    }

    private struct SharedListRow: View {
        @State private var isOn: OptimisticValue<Bool>

        let list: ReminderListView
        let isShared: Bool
        let model: AssistantsModel

        init(list: ReminderListView, isShared: Bool, model: AssistantsModel) {
            isOn = OptimisticValue(isShared)
            self.list = list
            self.isShared = isShared
            self.model = model
        }

        var body: some View {
            Toggle(
                isOn: Binding(
                    get: { isOn.value },
                    set: { shared in
                        Task {
                            await isOn.change(to: shared) {
                                await model.setShared(shared, reminderList: list.id)
                            }
                        }
                    })
            ) {
                HStack(spacing: Theme.Space.m) {
                    CalendarDot(hex: list.color)
                    Text(list.title).lineLimit(1).truncationMode(.tail)
                }
            }
            .onChange(of: isShared) { isOn.receive(isShared) }
        }
    }

    // MARK: - Activity

    private struct ActivitySection: View {
        /// Number of recent activity entries shown when collapsed.
        private static let few = 6

        @State private var showsAll = false

        let calls: [AssistantActivityView]
        let model: AssistantsModel

        var body: some View {
            Section {
                // Identical consecutive calls have no unique ID, so key by index.
                ForEach(
                    Array(calls.prefix(showsAll ? calls.count : Self.few).enumerated()),
                    id: \.offset
                ) { _, call in
                    ActivityRow(call: call)
                }
                HStack(spacing: Theme.Space.m) {
                    if calls.count > Self.few {
                        Button(showsAll ? "Show less" : "Show all") {
                            Theme.Motion.run { showsAll.toggle() }
                        }
                    }
                    Button("Clear") { Task { await model.clearActivity() } }
                }
                .buttonStyle(.dazeSmall)
            } header: {
                Text("Recent activity")
            } footer: {
                Text("Stores the last 50 requests locally without event or reminder content.")
            }
        }
    }

    private struct ActivityRow: View {
        let call: AssistantActivityView

        var body: some View {
            HStack(alignment: .firstTextBaseline, spacing: Theme.Space.m) {
                Text(AssistantWording.title(of: call))
                    .font(call.changed ? Theme.Typeface.strong : Theme.Typeface.body)
                if call.failed {
                    Text("Failed").font(Theme.Typeface.note).foregroundStyle(.dazeDanger)
                }
                Spacer(minLength: Theme.Space.m)
                Text(
                    "\(call.assistant), \(Date(ms: call.atMs), format: .dateTime.month().day().hour().minute())"
                )
                .font(Theme.Typeface.note)
                .foregroundStyle(.dazeMuted)
                .lineLimit(1)
            }
            .accessibilityElement(children: .combine)
        }
    }

    // MARK: - Port

    private struct PortSection: View {
        @State private var isChanging = false

        let port: UInt16
        let model: AssistantsModel

        var body: some View {
            Section("Connection") {
                LabeledContent {
                    Button("Change") { isChanging = true }
                        .buttonStyle(.dazeSmall)
                        .accessibilityLabel("Change port")
                        .centerCard(isPresented: $isChanging) {
                            PortCard(port: port) {
                                isChanging = false
                            } change: { port in
                                isChanging = false
                                Task { await model.setPort(port) }
                            }
                        }
                } label: {
                    Text("Port \(String(port))")
                    FormNote("Local connections only.")
                }
            }
        }
    }

    private struct PortCard: View {
        @FocusState private var isTyping: Bool
        @State private var text: String

        let cancel: () -> Void
        let change: (UInt16) -> Void

        init(port: UInt16, cancel: @escaping () -> Void, change: @escaping (UInt16) -> Void) {
            text = String(port)
            self.cancel = cancel
            self.change = change
        }

        var body: some View {
            let port = AssistantsModel.port(from: text)
            VStack(alignment: .leading, spacing: Theme.Space.l) {
                Text("Change port")
                    .font(Theme.Typeface.page)
                    .accessibilityAddTraits(.isHeader)
                TextField("", text: $text)
                    .focused($isTyping)
                    .fieldSurface("Port", isInvalid: port == nil)
                    .onSubmit { if let port { change(port) } }
                FormNote(
                    "1024–65535. Update DAZE_MCP_PORT in existing assistant configurations."
                )
                HStack(spacing: Theme.Space.s) {
                    Spacer()
                    Button("Cancel", role: .cancel, action: cancel)
                        .buttonStyle(.dazeQuiet)
                    Button("Change") { if let port { change(port) } }
                        .buttonStyle(.dazePrimary)
                        .disabled(port == nil)
                }
            }
            .padding(Theme.Editor.padding)
            .frame(width: 340)
            .background(.dazeCard)
            .onAppear { isTyping = true }
            .onKeyPress(.escape) {
                cancel()
                return .handled
            }
        }
    }

    #if DEBUG
        #Preview("Assistants") {
            AssistantsPreview()
        }

        private struct AssistantsPreview: View {
            @State private var model = AppModel(engine: EngineClient { SampleEngine() })

            var body: some View {
                AssistantsSettingsView(commands: SettingsCommands(engine: model.engine))
                    .environment(model)
                    .floatingHost()
                    .frame(width: 676, height: 900)
                    .task { await model.start() }
            }
        }
    #endif
#endif
