#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// Root iOS container managing navigation state, sheets, full-screen editor, and error alerts.
    struct PhoneRoot: View {
        @Environment(\.scenePhase) private var scenePhase
        @State private var phone: PhoneCalendar

        init(model: AppModel, defaults: UserDefaults = .standard) {
            phone = PhoneCalendar(model: model, defaults: defaults)
        }

        var body: some View {
            @Bindable var model = phone.model
            @Bindable var reminders = phone.model.reminders
            PhoneMainScreen()
                .editScopePrompt(model.scopePrompter)
                .reminderDeletion(model)
                // Defer root alerts while a sheet or editor covers the screen.
                .noticeCard(model, isEnabled: phone.sheet == nil && model.editorRequest == nil && reminders.form == nil)
                .floatingHost()
                .background { Rectangle().fill(.dazeWindow).ignoresSafeArea() }
                .dazeLook(model.appearance)
                .sheet(item: front) { PhoneFront(front: $0) }
                .fullScreenCover(item: $model.editorRequest) { _ in
                    EventEditorSheet()
                        .floatingHost()
                        .background { Rectangle().fill(.dazeWindow).ignoresSafeArea() }
                        .dazeLook(model.appearance)
                }
                .fullScreenCover(item: $reminders.form) { _ in
                    ReminderEditorSheet()
                        .floatingHost()
                        .background { Rectangle().fill(.dazeWindow).ignoresSafeArea() }
                        .dazeLook(model.appearance)
                }
                .task {
                    phone.start()
                    await model.start()
                }
                .onChange(of: scenePhase) { _, scenePhase in
                    if scenePhase == .active { Task { await model.becameActive() } }
                    // Flush debounced reminder completion updates before the app suspends.
                    if scenePhase == .background { Task { await model.reminders.flush() } }
                }
                .sensoryFeedback(.success, trigger: reminders.completions)
                .onChange(of: model.clock.today) { phone.todayChanged(from: $0, to: $1) }
                .onChange(of: model.clock.context) { phone.datesChanged() }
                .onChange(of: model.occurrences) { phone.eventsReloaded() }
                // Dismiss the event sheet when an error notice appears so the alert is visible.
                .onChange(of: model.notice?.title) { if model.notice != nil { phone.closeEvent() } }
                // Run immediately on appear to handle cold launches from a tapped notification.
                .onChange(of: model.pushes?.opening, initial: true) { _, opening in
                    guard let opening else { return }
                    if !model.sync.isAsking { phone.sheet = nil }
                    model.pushes?.opened(opening)
                    phone.show(opening.alert)
                }
                // Inject environment values outermost so presented sheets inherit them.
                .environment(phone)
                .environment(model)
        }

        /// Unified sheet binding (SwiftUI presents only one sheet per view at a time).
        private var front: Binding<PhoneFront.Kind?> {
            Binding {
                if phone.openEvent != nil { return .event }
                if phone.model.reminders.openCard != nil { return .reminder }
                return phone.sheet.map(PhoneFront.Kind.sheet)
            } set: { front in
                guard front == nil else { return }
                if phone.openEvent != nil || phone.model.reminders.openCard != nil {
                    phone.closeEvent()
                } else {
                    phone.sheet = nil
                }
            }
        }
    }

    extension View {
        /// Presents `model.notice` as an alert dialog when enabled.
        func noticeCard(_ model: AppModel, isEnabled: Bool = true) -> some View {
            question(
                { Text($0.title) },
                presenting: Binding {
                    isEnabled ? model.notice : nil
                } set: {
                    model.notice = $0
                }
            ) { _ in
                Button("OK") {}
            } message: {
                Text($0.message)
            }
        }
    }

    /// Modal sheet content router for iOS.
    private struct PhoneFront: View {
        enum Kind: Identifiable, Hashable {
            case event
            case reminder
            case sheet(PhoneCalendar.Sheet)

            var id: Self { self }
        }

        @Environment(AppModel.self) private var model

        let front: Kind

        var body: some View {
            Group {
                switch front {
                case .event: PhoneEventCard()
                case .reminder: PhoneReminderCard()
                case .sheet(.search): PhoneSearch()
                case .sheet(.calendars): PhoneCalendarsCard()
                case .sheet(.settings): PhoneSettings(model: model)
                case .sheet(.addCalendar):
                    AddCalendarSheet(
                        model: AddCalendarModel(
                            engine: model.engine, usedColors: model.calendars.map(\.color),
                            offersICloud: model.iCloud.state == .connected),
                        onFinish: { _ in })
                }
            }
            .dazeLook(model.appearance)
        }
    }

    private struct PhoneMainScreen: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.verticalSizeClass) private var height
        /// Kept here so the day and week views share a scroll position.
        @State private var grid = PhoneGridState()

        var body: some View {
            let mode = phone.position.mode
            VStack(spacing: 0) {
                PhoneHeader()
                switch model.phase {
                case .failed(let notice):
                    EmptyPage(LocalizedStringKey(notice.title), icon: .warning, message: Text(notice.message)) {
                        Button("Try again") { Task { await model.start() } }
                            .buttonStyle(.dazePrimary)
                    }
                case .starting, .ready:
                    ZStack {
                        ForEach([mode]) { mode in
                            calendar(for: mode)
                                .transition(ZoomTransition(travel: phone.travel))
                        }
                    }
                    .clipShape(BelowHeader())
                }
            }
            // Includes the header, which changes height between views.
            .motion(Theme.Motion.page, value: mode)
            // Coming back from another view, the grid opens at the current time again.
            .onChange(of: mode.showsGrid) { _, showsGrid in
                if !showsGrid { grid = PhoneGridState() }
            }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                if height != .compact { PhoneDock() }
            }
        }

        @ViewBuilder private func calendar(for mode: PhoneViewMode) -> some View {
            switch mode {
            case .month: PhoneMonthView()
            case .week: PhoneTimeGrid(position: phone.position, state: grid)
            case .day:
                VStack(spacing: 0) {
                    PhoneWeekStrip(day: phone.position.day)
                    PhoneTimeGrid(position: phone.position, state: grid)
                }
            case .agenda: PhoneAgendaView()
            }
        }
    }

    /// Clips a zooming view at the header, and lets it run under the dock and the safe areas.
    private nonisolated struct BelowHeader: Shape {
        func path(in rect: CGRect) -> Path {
            Path(
                CGRect(
                    x: rect.minX - 100, y: rect.minY, width: rect.width + 200,
                    height: rect.height + 400))
        }
    }
#endif
