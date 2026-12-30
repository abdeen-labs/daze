#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// The iPhone app's one screen: the calendar under its title, with the dock floating over it.
    /// Everything else comes up in front.
    struct PhoneRoot: View {
        @Environment(\.scenePhase) private var scenePhase
        @State private var phone: PhoneCalendar

        init(model: AppModel, defaults: UserDefaults = .standard) {
            phone = PhoneCalendar(model: model, defaults: defaults)
        }

        var body: some View {
            @Bindable var model = phone.model
            PhoneMainScreen()
                .onGeometryChange(for: Bool.self) {
                    $0.size.width >= PhonePosition.wideWidth
                } action: {
                    phone.setWide($0)
                }
                .editScopePrompt(model.scopePrompter)
                // A question can't appear beneath a sheet, so it waits, or the sheet asks it.
                .noticeCard(model, isEnabled: phone.sheet == nil && model.editorRequest == nil)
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
                .task {
                    phone.start()
                    await model.start()
                }
                .onChange(of: scenePhase) { _, scenePhase in
                    if scenePhase == .active { Task { await model.becameActive() } }
                }
                .onChange(of: model.clock.today) { phone.todayChanged(from: $0, to: $1) }
                .onChange(of: model.clock.context) { phone.datesChanged() }
                .onChange(of: model.occurrences) { phone.eventsReloaded() }
                // A failure is said on the screen beneath the event's card.
                .onChange(of: model.notice?.title) { if model.notice != nil { phone.closeEvent() } }
                // From the start, because a tap on a notification can be what launched Daze.
                .onChange(of: model.pushes?.opening, initial: true) { _, opening in
                    guard let opening else { return }
                    if !model.sync.isAsking { phone.sheet = nil }
                    model.pushes?.opened(opening)
                    phone.show(opening.alert)
                }
                // Last, so that the sheets have them too.
                .environment(phone)
                .environment(model)
        }

        /// One at a time: a sheet can't open while another is still there.
        private var front: Binding<PhoneFront.Kind?> {
            Binding {
                if phone.openEvent != nil { return .event }
                return phone.sheet.map(PhoneFront.Kind.sheet)
            } set: { front in
                guard front == nil else { return }
                if phone.openEvent != nil { phone.closeEvent() } else { phone.sheet = nil }
            }
        }
    }

    extension View {
        /// Shows the model's last failure on this view.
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

    /// What is in front of the calendar.
    private struct PhoneFront: View {
        enum Kind: Identifiable, Hashable {
            case event
            case sheet(PhoneCalendar.Sheet)

            var id: Self { self }
        }

        @Environment(AppModel.self) private var model

        let front: Kind

        var body: some View {
            Group {
                switch front {
                case .event: PhoneEventCard()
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

        var body: some View {
            VStack(spacing: 0) {
                PhoneHeader()
                switch model.phase {
                case .failed(let notice):
                    EmptyPage(LocalizedStringKey(notice.title), icon: .warning, message: Text(notice.message)) {
                        Button("Try again") { Task { await model.start() } }
                            .buttonStyle(.dazePrimary)
                    }
                case .starting, .ready:
                    calendar
                }
            }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                if height != .compact { PhoneDock() }
            }
        }

        @ViewBuilder private var calendar: some View {
            switch phone.position.mode {
            case .month: PhoneMonthView()
            case .days, .day: PhoneTimeGrid()
            case .agenda: PhoneAgendaView()
            }
        }
    }
#endif
