#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Popover content for the menu bar extra.
    struct MenuBarPanel: View {
        @Environment(AppModel.self) private var model
        @Environment(\.appearsActive) private var appearsActive
        @Environment(\.dismiss) private var dismiss
        @Environment(\.openWindow) private var openWindow

        let mainWindow: MainWindowOpener
        /// Fixed only in previews and tests.
        var fixedNow: Date?

        @State private var occurrences: [OccurrenceView]?
        @State private var openings = 0

        var body: some View {
            VStack(alignment: .leading, spacing: 0) {
                if case .failed(let notice) = model.phase {
                    MenuBarNote(
                        icon: .warning, title: notice.title,
                        message: notice.message, action: "Try again"
                    ) {
                        Task { await model.start() }
                    }
                } else if let occurrences {
                    if model.calendars.isEmpty {
                        MenuBarNote(
                            icon: .calendar, title: String(localized: "No calendars"),
                            message: String(localized: "Add a calendar to see events here."),
                            action: "Add calendar"
                        ) {
                            showSettings(.addCalendar)
                        }
                    } else {
                        // Updates in-progress and remaining events every minute.
                        TimelineView(.everyMinute) { timeline in
                            let now = fixedNow ?? timeline.date
                            MenuBarEventList(
                                agenda: MenuBarAgenda(
                                    occurrences, nowMs: now.ms, in: model.clock.context),
                                nowMs: now.ms, open: open, openToday: openToday)
                        }
                    }
                }
                MenuBarAlertStatus(today: model.clock.today)
                MenuLine().padding(.horizontal, 6)
                MenuBarCommands(
                    openSettings: { showSettings(model.settingsDestination) },
                    newEvent: newEvent, openApp: openApp)
            }
            .padding(.vertical, Theme.Space.m)
            .frame(width: 320)
            .background(.dazeCard)
            .dazeLook(model.appearance)
            .task(id: Reload(model, openings: openings)) { await load() }
            .onChange(of: appearsActive, initial: true) { _, isOpen in
                guard isOpen else { return }
                openings += 1
                // The permission may have changed in System Settings.
                model.alerts.alertsMayHaveChanged()
            }
        }

        /// Dependencies that invalidate the displayed occurrence list.
        private struct Reload: Equatable {
            let isReady: Bool
            let today: Day
            let context: DateContext
            let calendars: [CalendarView]
            let alertsRevision: Int
            let openings: Int

            init(_ model: AppModel, openings: Int) {
                isReady = model.phase == .ready
                today = model.clock.today
                context = model.clock.context
                calendars = model.calendars
                // The engine reports every change to events as an alert change too.
                alertsRevision = model.alertsRevision
                self.openings = openings
            }
        }

        private func load() async {
            guard model.phase == .ready else { return }
            let today = model.clock.today
            let instants = model.clock.context.instants(in: today..<today + 2)
            // Keep the previous list on failure; the main window surfaces engine errors.
            guard
                let loaded = try? await model.engine.run({
                    try $0.occurrences(startMs: instants.lowerBound, endMs: instants.upperBound)
                }), !Task.isCancelled
            else { return }
            occurrences = loaded
        }

        // MARK: Actions

        private func open(_ occurrence: OccurrenceView) {
            openApp()
            model.show(
                eventID: occurrence.eventId, key: occurrence.key, startMs: occurrence.startMs)
        }

        private func openToday() {
            openApp()
            model.goToToday()
        }

        private func newEvent() {
            openApp()
            if model.editorRequest == nil { model.createEvent() }
        }

        private func openApp() {
            dismiss()
            mainWindow.open()
        }

        private func showSettings(_ destination: SettingsDestination) {
            model.settingsDestination = destination
            dismiss()
            NSApp.activate()
            openWindow(id: SettingsView.id)
        }
    }

    // MARK: - Events

    private struct MenuBarEventList: View {
        @Environment(AppModel.self) private var model

        let agenda: MenuBarAgenda
        let nowMs: Int64
        let open: (OccurrenceView) -> Void
        let openToday: () -> Void

        var body: some View {
            let context = model.clock.context
            let today = context.day(atMs: nowMs)
            VStack(alignment: .leading, spacing: 0) {
                MenuBarHeading(title: "Today", detail: dayName(today, context))
                if agenda.today.isEmpty {
                    Text("No more events today")
                        .foregroundStyle(.dazeMuted)
                        .padding(.horizontal, 16)
                        .padding(.vertical, 4)
                }
                rows(agenda.today)
                if agenda.moreToday > 0 {
                    Button("\(agenda.moreToday) more", action: openToday)
                        .buttonStyle(MenuBarRowStyle(inset: 28))
                        .foregroundStyle(.dazeMuted)
                }
                if !agenda.tomorrow.isEmpty {
                    MenuBarHeading(title: "Tomorrow", detail: dayName(today + 1, context))
                        .padding(.top, 6)
                    rows(agenda.tomorrow)
                }
            }
        }

        private func rows(_ occurrences: [OccurrenceView]) -> some View {
            ForEach(occurrences, id: \.id) { occurrence in
                let time = MenuBarAgenda.time(
                    of: occurrence, nowMs: nowMs, in: model.clock.context)
                Button {
                    open(occurrence)
                } label: {
                    MenuBarEventRow(
                        title: occurrence.displayTitle, time: time, color: occurrence.color,
                        treatment: occurrence.treatment)
                }
                .buttonStyle(MenuBarRowStyle())
                .accessibilityLabel(
                    occurrence.accessibilityDescription(
                        calendarName: model.calendar(id: occurrence.calendarId)?.name,
                        in: model.clock.context))
            }
        }

        private func dayName(_ day: Day, _ context: DateContext) -> String {
            context.format(day, context.style.weekday(.wide).month(.abbreviated).day())
        }
    }

    private struct MenuBarHeading: View {
        let title: LocalizedStringKey
        let detail: String

        var body: some View {
            HStack(alignment: .firstTextBaseline) {
                Text(title).font(Theme.Typeface.section)
                Spacer()
                Text(detail).font(Theme.Typeface.note).foregroundStyle(.dazeMuted)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 4)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
        }
    }

    private struct MenuBarEventRow: View {
        let title: String
        let time: String
        let color: String
        let treatment: EventTreatment

        var body: some View {
            HStack(alignment: .firstTextBaseline, spacing: 9) {
                CalendarDot(hex: color, size: 9, isHollow: treatment != .normal)
                Text(title)
                    .font(Theme.Typeface.strong)
                    .strikethrough(treatment == .declined)
                    .foregroundStyle(treatment == .declined ? .dazeMuted : .dazeInk)
                    .lineLimit(1)
                Spacer(minLength: 8)
                Text(time)
                    .monospacedDigit()
                    .foregroundStyle(.dazeMuted)
                    .fixedSize()
            }
        }
    }

    // MARK: - Alerts

    /// Displays the next scheduled alert and any notification permission or delivery issues.
    private struct MenuBarAlertStatus: View {
        @Environment(AppModel.self) private var model
        @Environment(\.openURL) private var openURL

        let today: Day

        var body: some View {
            let alerts = model.alerts
            VStack(alignment: .leading, spacing: 4) {
                switch alerts.permission {
                case .denied:
                    problem(.bellOff, "Notifications are turned off.")
                case .quiet:
                    problem(.bell, "Notification banners are turned off.")
                case .allowed, .notAsked, .unavailable:
                    if let next = alerts.next {
                        line(.bell) {
                            Text("Next alert \(time(of: next)): \(AlertWording.title(next))")
                        }
                    }
                }
                if let error = alerts.lastError {
                    line(.warning) { Text(error.title) }
                        .help(error.message)
                }
            }
            .font(Theme.Typeface.note)
            .foregroundStyle(.dazeMuted)
            .padding(.horizontal, 16)
            .padding(.top, isEmpty ? 0 : 8)
        }

        private var isEmpty: Bool {
            let alerts = model.alerts
            return alerts.lastError == nil && alerts.next == nil && alerts.permission != .denied
                && alerts.permission != .quiet
        }

        private func problem(_ icon: DazeIcon, _ text: LocalizedStringKey) -> some View {
            HStack(alignment: .firstTextBaseline) {
                line(icon) { Text(text) }
                Spacer(minLength: 4)
                Button("Change") {
                    if let url = Self.settingsURL { openURL(url) }
                }
                .buttonStyle(.dazeSmall)
                .help("Open notification settings")
            }
        }

        private func line(_ icon: DazeIcon, @ViewBuilder text: () -> some View) -> some View {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Icon(icon, size: 15)
                text()
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }

        private func time(of alert: AlertView) -> String {
            let context = model.clock.context
            let time = context.time(ms: alert.fireAtMs)
            let day = context.day(atMs: alert.fireAtMs)
            if day == today { return String(localized: "at \(time)", comment: "Next alert at 9:00 AM") }
            if day == today + 1 { return String(localized: "tomorrow at \(time)") }
            let name = context.format(day, context.style.weekday(.wide))
            return String(localized: "\(name) at \(time)", comment: "Next alert Friday at 9:00 AM")
        }

        /// Daze's page in the Notifications settings.
        private static let settingsURL = Bundle.main.bundleIdentifier.flatMap {
            URL(string: "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=\($0)")
        }
    }

    // MARK: - Commands and pieces

    private struct MenuBarCommands: View {
        let openSettings: () -> Void
        let newEvent: () -> Void
        let openApp: () -> Void

        var body: some View {
            VStack(spacing: 0) {
                command("New event", "⌘N", action: newEvent)
                    .keyboardShortcut("n")
                command("Open Daze", nil, action: openApp)
                command("Settings", "⌘,", action: openSettings)
                    .keyboardShortcut(",")
                command("Quit Daze", "⌘Q") { NSApp.terminate(nil) }
                    .keyboardShortcut("q")
                    .help("Alerts pause until Daze is reopened")
            }
        }

        private func command(
            _ title: LocalizedStringKey, _ shortcut: String?, action: @escaping () -> Void
        ) -> some View {
            Button(action: action) {
                HStack {
                    Text(title)
                    Spacer()
                    if let shortcut {
                        Text(verbatim: shortcut)
                            .foregroundStyle(.dazeMuted)
                            .accessibilityHidden(true)
                    }
                }
            }
            .buttonStyle(MenuBarRowStyle())
        }
    }

    /// Placeholder message with an action button.
    private struct MenuBarNote: View {
        let icon: DazeIcon
        let title: String
        let message: String
        let action: LocalizedStringKey
        let perform: () -> Void

        var body: some View {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Icon(icon).foregroundStyle(.dazeMuted)
                VStack(alignment: .leading, spacing: 4) {
                    Text(title).font(Theme.Typeface.strong)
                    Text(message)
                        .foregroundStyle(.dazeMuted)
                        .fixedSize(horizontal: false, vertical: true)
                    Button(action, action: perform)
                        .buttonStyle(.dazeSmall)
                        .padding(.top, 2)
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
        }
    }

    /// Menu-item-style hover highlight button style.
    private struct MenuBarRowStyle: ButtonStyle {
        var inset = 10.0

        func makeBody(configuration: Configuration) -> some View {
            Row(configuration: configuration, inset: inset)
        }

        private struct Row: View {
            let configuration: Configuration
            let inset: Double
            @State private var isHovered = false

            var body: some View {
                configuration.label
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.leading, inset)
                    .padding(.trailing, 10)
                    .padding(.vertical, 4)
                    .frame(minHeight: 30)
                    .background {
                        if isHovered || configuration.isPressed {
                            RoundedRectangle(cornerRadius: Theme.Radius.menuRow)
                                .fill(.dazeHighlight)
                        }
                    }
                    .contentShape(.rect)
                    .padding(.horizontal, 6)
                    .onHover { isHovered = $0 }
            }
        }
    }

    #if DEBUG
        #Preview("Menu bar panel") {
            MenuBarPanel(mainWindow: MainWindowOpener())
                .sampleModel()
        }
    #endif
#endif
