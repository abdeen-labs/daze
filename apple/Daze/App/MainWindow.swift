#if os(macOS)
    import SwiftUI

    /// The app's one window: the sidebar, the calendar and the toolbar, plus the sheets and
    /// alerts that belong to the window as a whole.
    struct MainWindow: View {
        static let id = "main"

        @Environment(AppModel.self) private var model
        @State private var calendarWidth: CGFloat = 0

        var body: some View {
            @Bindable var model = model
            NavigationSplitView {
                SidebarView()
                    .navigationSplitViewColumnWidth(min: 200, ideal: 230, max: 320)
            } detail: {
                MainContent()
                    .frame(minWidth: 560, minHeight: 420)
                    .onGeometryChange(for: CGFloat.self, of: \.size.width) { calendarWidth = $0 }
                    .navigationTitle(model.periodTitle)
                    .toolbar(removing: .title)
                    .toolbar { CalendarToolbar(model: model, width: calendarWidth) }
            }
            .task { await model.start() }
            .focusedSceneValue(\.calendarWindow, model)
            .sheet(item: $model.editorRequest) { request in
                EventEditorView(request: request)
            }
            .editScopePrompt(model.scopePrompter)
            .alert(model.notice?.title ?? "", item: $model.notice) { _ in
                Button("OK") {}
            } message: { notice in
                Text(notice.message)
            }
        }
    }

    private struct MainContent: View {
        @Environment(AppModel.self) private var model

        var body: some View {
            if case .failed(let notice) = model.phase {
                ContentUnavailableView {
                    Label(notice.title, systemImage: "exclamationmark.triangle")
                } description: {
                    Text(notice.message)
                } actions: {
                    Button("Try Again") {
                        Task { await model.start() }
                    }
                    .buttonStyle(.dazeSecondary)
                }
            } else {
                CalendarContentView()
            }
        }
    }

    /// Daze's own controls in the window's toolbar, without the glass the system would put
    /// behind them.
    private struct CalendarToolbar: ToolbarContent {
        private static let icon = DazeButtonStyle(kind: .quiet, size: .toolbar, isIcon: true)

        let model: AppModel
        /// The calendar's, which the toolbar's part above it shares.
        let width: CGFloat

        var body: some ToolbarContent {
            ToolbarItem(placement: .navigation) {
                PeriodTitle(
                    title: model.periodTitle, days: model.periodDays, context: model.clock.context,
                    room: PeriodTitle.room(inWidth: width))
            }
            .sharedBackgroundVisibility(.hidden)
            ToolbarSpacer(.flexible)
            ToolbarItem(placement: .primaryAction) {
                HStack(spacing: 0) {
                    Button("Previous", systemImage: "chevron.left") { model.movePeriod(by: -1) }
                        .buttonStyle(Self.icon)
                        .help("Show the previous period")
                    Button("Next", systemImage: "chevron.right") { model.movePeriod(by: 1) }
                        .buttonStyle(Self.icon)
                        .help("Show the next period")
                    Button("Today") { model.goToToday() }
                        .buttonStyle(DazeButtonStyle(kind: .quiet, size: .toolbar))
                        .help("Go to today")
                }
            }
            .sharedBackgroundVisibility(.hidden)
            ToolbarItem(placement: .primaryAction) {
                SegmentedChoice(
                    label: "View",
                    selection: Binding(get: { model.viewMode }, set: { model.setViewMode($0) }),
                    choices: ViewMode.allCases, size: .toolbar
                ) { Text($0.label) }
                .padding(.horizontal, Theme.Space.s)
            }
            .sharedBackgroundVisibility(.hidden)
            ToolbarItem(placement: .primaryAction) {
                let showsWords = PeriodTitle.leavesRoomForWords(inWidth: width)
                Button {
                    model.createEvent()
                } label: {
                    if showsWords {
                        Label("New Event", systemImage: "plus").labelStyle(.titleAndIcon)
                    } else {
                        Label("New Event", systemImage: "plus")
                    }
                }
                .buttonStyle(DazeButtonStyle(kind: .primary, size: .toolbar, isIcon: !showsWords))
                .help("Create an event")
                .padding(.trailing, Theme.Space.s)
            }
            .sharedBackgroundVisibility(.hidden)
            .visibilityPriority(.high)
        }
    }

    #if DEBUG
        #Preview("Window") {
            MainWindow()
                .sampleModel()
                .frame(width: 1120, height: 760)
        }
    #endif
#endif
