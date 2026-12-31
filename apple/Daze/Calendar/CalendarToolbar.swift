#if os(macOS)
    import SwiftUI

    /// Top toolbar displaying the period picker, navigation controls, search, view switcher, and
    /// new-event button.
    struct CalendarToolbar: View {
        @Environment(AppModel.self) private var model
        @ScaledMetric(relativeTo: .subheadline) private var labelWidth = Theme.Grid.labelWidth
        @State private var picksDay = false
        @State private var width: CGFloat = 1000

        var body: some View {
            HStack(spacing: Theme.Space.m) {
                Button {
                    picksDay = true
                } label: {
                    PeriodTitle(
                        title: model.periodTitle, shortTitle: model.shortPeriodTitle,
                        days: model.periodDays, months: monthsOfYear,
                        context: model.clock.context)
                        .contentShape(.rect)
                }
                .buttonStyle(.plain)
                .help("Go to date")
                .accessibilityLabel("Go to date")
                .accessibilityValue(model.periodTitle)
                .floating(isPresented: $picksDay) {
                    DayPicker(
                        context: model.clock.context, today: model.clock.today,
                        selection: model.selectedDay, band: model.periodDays
                    ) {
                        picksDay = false
                        model.go(to: $0)
                    }
                    .onKeyPress(.escape) {
                        picksDay = false
                        return .handled
                    }
                }
                .padding(.trailing, Theme.Space.s)
                .layoutPriority(1)
                Button("Previous period", icon: .left) { model.movePeriod(by: -1) }
                    .buttonStyle(.dazeIcon)
                    .help("Previous period")
                Button("Today") { model.goToToday() }
                    .buttonStyle(.dazeSecondary)
                    .fixedSize()
                    .help("Go to today")
                Button("Next period", icon: .right) { model.movePeriod(by: 1) }
                    .buttonStyle(.dazeIcon)
                    .help("Next period")
                Spacer(minLength: 0)
                SearchButton()
                let mode = Binding(get: { model.viewMode }, set: { model.setViewMode($0) })
                if width >= Theme.Toolbar.switcherWidth {
                    SegmentedChoice(label: "View", selection: mode, choices: ViewMode.allCases) {
                        Text($0.label)
                    }
                    .fixedSize()
                } else {
                    ChoiceMenu("View", selection: mode, current: Text(model.viewMode.label)) {
                        ForEach(ViewMode.allCases, id: \.self) { Text($0.label).tag($0) }
                    }
                    .fixedSize()
                }
                let showsWords = width >= Theme.Toolbar.wordsWidth
                Button("New event", icon: .plus) { model.createEvent() }
                    .buttonStyle(DazeButtonStyle(kind: .primary, isIcon: !showsWords))
                    .fixedSize()
                    .help("New event")
            }
            // Leave room for the window's buttons and the sidebar button when the sidebar is hidden.
            .padding(
                .leading,
                model.showsAgenda
                    ? labelWidth + Theme.Grid.gap / 2 : Theme.Toolbar.titleBesideButtons)
            .padding(.trailing, 14)
            .frame(height: Theme.Toolbar.height)
            .background { Color.clear.movesWindow() }
            .onGeometryChange(for: CGFloat.self, of: \.size.width) { width = $0 }
            .accessibilityElement(children: .contain)
        }

        private var monthsOfYear: [Day] {
            guard model.viewMode == .month else { return [] }
            let january = Day(year: model.focusedDay.components.year, month: 1, day: 1)
            return (0..<12).map { january.adding(months: $0) }
        }
    }

    private struct SearchButton: View {
        @Environment(AppModel.self) private var model

        var body: some View {
            @Bindable var model = model
            Button("Search events", icon: .search) { model.showsSearch = true }
                .buttonStyle(.dazeIcon)
                .help("Search events (⌘F)")
                .floating(isPresented: $model.showsSearch, edge: .trailing) { EventSearch() }
        }
    }
#endif
