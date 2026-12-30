#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Popover content for the menu bar extra.
    struct MenuBarPanel: View {
        @Environment(AppModel.self) private var model
        @Environment(\.appearsActive) private var appearsActive
        @Environment(\.dismiss) private var dismiss
        @Environment(\.openSettings) private var openSettings

        let mainWindow: MainWindowOpener
        /// Fixed only in previews and tests.
        var fixedNow: Date?

        @State private var occurrences: [OccurrenceView]?
        @State private var openings = 0

        var body: some View {
            VStack(alignment: .leading, spacing: 0) {
                if case .failed(let notice) = model.phase {
                    MenuBarNote(
                        symbol: "exclamationmark.triangle", title: notice.title,
                        message: notice.message, action: "Try Again"
                    ) {
                        Task { await model.start() }
                    }
                } else if let occurrences {
                    if model.calendars.isEmpty {
                        MenuBarNote(
                            symbol: "calendar.badge.plus", title: String(localized: "No Calendars"),
                            message: String(localized: "Add a calendar to see events here."),
                            action: "Add Calendar…"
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
                Divider()
                    .padding(.horizontal, 10)
                    .padding(.vertical, 5)
                MenuBarCommands(
                    openSettings: { showSettings(model.settingsDestination) },
                    newEvent: newEvent, openApp: openApp)
            }
            .padding(.vertical, 6)
            .frame(width: 320)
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
            openSettings()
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
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 4)
                }
                rows(agenda.today)
                if agenda.moreToday > 0 {
                    Button("\(agenda.moreToday) More…", action: openToday)
                        .buttonStyle(MenuBarRowStyle(inset: 25))
                        .foregroundStyle(.secondary)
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
                Text(title)
                    .fontWeight(.semibold)
                Spacer()
                Text(detail)
                    .foregroundStyle(.secondary)
            }
            .font(.subheadline)
            .padding(.horizontal, 14)
            .padding(.vertical, 4)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
        }
    }

    private struct MenuBarEventRow: View {
        @Environment(\.colorScheme) private var scheme
        @Environment(\.colorSchemeContrast) private var contrast

        let title: String
        let time: String
        let color: String
        let treatment: EventTreatment

        var body: some View {
            let mark = EventPalette(hex: color, scheme, contrast).mark.color
            HStack(spacing: 8) {
                dot(mark)
                    .frame(width: 8, height: 8)
                Text(title)
                    .strikethrough(treatment == .declined)
                    .foregroundStyle(treatment == .declined ? .secondary : .primary)
                    .lineLimit(1)
                Spacer(minLength: 8)
                Text(time)
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                    .fixedSize()
            }
        }

        /// Same status dots as the month view: filled, half-filled, or hollow.
        @ViewBuilder private func dot(_ mark: Color) -> some View {
            switch treatment {
            case .normal:
                Circle().fill(mark)
            case .tentative:
                Circle().strokeBorder(mark, lineWidth: 1.5)
                    .background(alignment: .leading) {
                        Circle().fill(mark).mask(alignment: .leading) {
                            Rectangle().frame(width: 4)
                        }
                    }
            case .declined, .free:
                Circle().strokeBorder(mark, lineWidth: 1.5)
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
                    problem("bell.slash", "Notifications are turned off.")
                case .quiet:
                    problem("bell.badge", "Notification banners are turned off.")
                case .allowed, .notAsked, .unavailable:
                    if let next = alerts.next {
                        line("bell") {
                            Text("Next alert \(time(of: next)): \(AlertWording.title(next))")
                        }
                    }
                }
                if let error = alerts.lastError {
                    line("exclamationmark.triangle") { Text(error.title) }
                        .help(error.message)
                }
            }
            .font(.subheadline)
            .foregroundStyle(.secondary)
            .padding(.horizontal, 14)
            .padding(.top, isEmpty ? 0 : 8)
        }

        private var isEmpty: Bool {
            let alerts = model.alerts
            return alerts.lastError == nil && alerts.next == nil && alerts.permission != .denied
                && alerts.permission != .quiet
        }

        private func problem(_ symbol: String, _ text: LocalizedStringKey) -> some View {
            HStack(alignment: .firstTextBaseline) {
                line(symbol) { Text(text) }
                Spacer(minLength: 4)
                Button("Change…") {
                    if let url = Self.settingsURL { openURL(url) }
                }
                .buttonStyle(DazeButtonStyle(kind: .secondary, size: .small))
                .help("Open notification settings")
            }
        }

        private func line(_ symbol: String, @ViewBuilder text: () -> some View) -> some View {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Image(systemName: symbol)
                    .accessibilityHidden(true)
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
                command("New Event", "⌘N", action: newEvent)
                    .keyboardShortcut("n")
                command("Open Daze", nil, action: openApp)
                command("Settings…", "⌘,", action: openSettings)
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
                            .foregroundStyle(.secondary)
                            .accessibilityHidden(true)
                    }
                }
            }
            .buttonStyle(MenuBarRowStyle())
        }
    }

    /// Placeholder message with an action button.
    private struct MenuBarNote: View {
        let symbol: String
        let title: String
        let message: String
        let action: LocalizedStringKey
        let perform: () -> Void

        var body: some View {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Image(systemName: symbol)
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 4) {
                    Text(title)
                        .fontWeight(.semibold)
                    Text(message)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    Button(action, action: perform)
                        .buttonStyle(DazeButtonStyle(kind: .secondary, size: .small))
                        .padding(.top, 2)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
        }
    }

    /// Menu-item-style hover highlight button style.
    private struct MenuBarRowStyle: ButtonStyle {
        var inset = 9.0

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
                    .padding(.trailing, 9)
                    .padding(.vertical, 4)
                    .background(
                        .primary.opacity(configuration.isPressed ? 0.16 : isHovered ? 0.09 : 0),
                        in: .rect(cornerRadius: 6))
                    .contentShape(.rect)
                    .padding(.horizontal, 5)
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
