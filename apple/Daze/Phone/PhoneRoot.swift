#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// The iPhone app's one screen: the calendar, with an event's details pushed on top and
    /// everything else in sheets.
    struct PhoneRoot: View {
        fileprivate enum Sheet: Identifiable {
            case calendars, settings
            var id: Self { self }
        }

        @Environment(\.scenePhase) private var scenePhase
        @State private var phone: PhoneCalendar
        @State private var sheet: Sheet?

        init(model: AppModel, defaults: UserDefaults = .standard) {
            phone = PhoneCalendar(model: model, defaults: defaults)
        }

        var body: some View {
            @Bindable var model = phone.model
            NavigationStack {
                PhoneMainScreen(sheet: $sheet)
                    .navigationDestination(
                        isPresented: Binding(
                            get: { phone.openEvent != nil },
                            set: { if !$0 { phone.closeEvent() } })
                    ) {
                        PhoneEventDetail()
                    }
            }
            .onGeometryChange(for: Bool.self) {
                $0.size.width >= PhonePosition.wideWidth
            } action: {
                phone.setWide($0)
            }
            .tint(.dazeAccentInk)
            .sheet(item: $sheet) { sheet in
                Group {
                    switch sheet {
                    case .calendars: PhoneCalendarsSheet(model: model)
                    case .settings: PhoneSettings(model: model)
                    }
                }
                .tint(.dazeAccentInk)
            }
            .sheet(item: $model.editorRequest) { request in
                EventEditorView(request: request)
                    .tint(.dazeAccentInk)
            }
            .editScopePrompt(model.scopePrompter)
            // An alert can't appear beneath a sheet, so it waits, or the sheet shows it.
            .noticeAlert(model, isEnabled: sheet == nil && model.editorRequest == nil)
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
            // From the start, because a tap on a notification can be what launched Daze.
            .onChange(of: model.pushes?.opening, initial: true) { _, opening in
                guard let opening else { return }
                if !model.sync.isAsking { sheet = nil }
                model.pushes?.opened(opening)
                phone.show(opening.alert)
            }
            // Last, so that the sheets have them too.
            .environment(phone)
            .environment(model)
        }
    }

    extension View {
        /// Shows the model's last failure on this view.
        func noticeAlert(_ model: AppModel, isEnabled: Bool = true) -> some View {
            let notice = Binding {
                isEnabled ? model.notice : nil
            } set: {
                model.notice = $0
            }
            return alert(notice.wrappedValue?.title ?? "", item: notice) { _ in
                Button("OK") {}
            } message: { notice in
                Text(notice.message)
            }
        }
    }

    extension View {
        /// Marks a button behind which something needs the person.
        fileprivate func attentionDot(_ isShown: Bool) -> some View {
            overlay(alignment: .topTrailing) {
                if isShown {
                    Circle().fill(.dazeAccentInk).frame(width: 7, height: 7)
                        .accessibilityHidden(true)
                }
            }
            .accessibilityValue(isShown ? Text("Needs attention") : Text(verbatim: ""))
        }
    }

    private struct PhoneMainScreen: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.verticalSizeClass) private var height

        @Binding var sheet: PhoneRoot.Sheet?

        var body: some View {
            Group {
                switch model.phase {
                case .failed(let notice):
                    ContentUnavailableView {
                        Label(notice.title, systemImage: "exclamationmark.triangle")
                    } description: {
                        Text(notice.message)
                    } actions: {
                        Button("Try Again") { Task { await model.start() } }
                    }
                case .starting, .ready:
                    calendar
                }
            }
            .navigationTitle(phone.position.title(in: model.clock.context))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                // A short screen has no room for a second bar.
                if height == .compact {
                    ToolbarItemGroup(placement: .topBarLeading) {
                        today
                        calendars
                        settings
                    }
                } else {
                    ToolbarItemGroup(placement: .bottomBar) {
                        today
                        Spacer()
                        calendars
                        settings
                    }
                }
                ToolbarItemGroup(placement: .topBarTrailing) {
                    viewMenu
                    Button("New Event", systemImage: "plus") { phone.createEvent() }
                        .disabled(model.phase != .ready)
                }
            }
        }

        @ViewBuilder private var calendar: some View {
            switch phone.position.mode {
            case .month: PhoneMonthView()
            case .days, .day: PhoneTimeGrid()
            case .agenda: PhoneAgendaView()
            }
        }

        private var today: some View {
            Button("Today") { phone.goToToday() }
        }

        private var calendars: some View {
            Button("Calendars", systemImage: "checklist") { sheet = .calendars }
                .attentionDot(needsAttention)
        }

        private var needsAttention: Bool {
            !model.google.problems.isEmpty
                || model.google.accounts.contains { model.google.state(of: $0).needsAttention }
        }

        private var settings: some View {
            Button("Settings", systemImage: "gearshape") { sheet = .settings }
                .attentionDot(!model.sync.state.attention.isEmpty)
        }

        private var viewMenu: some View {
            let mode = phone.position.mode
            return Menu {
                Picker(
                    "View", selection: Binding(get: { mode }, set: { phone.setMode($0) })
                ) {
                    ForEach(PhoneViewMode.allCases) { mode in
                        Label {
                            Text(mode.label(isWide: phone.position.isWide))
                        } icon: {
                            Image(systemName: mode.systemImage)
                        }
                        .tag(mode)
                    }
                }
            } label: {
                Label("View", systemImage: mode.systemImage)
            }
            .accessibilityValue(Text(mode.label(isWide: phone.position.isWide)))
        }
    }
#endif
