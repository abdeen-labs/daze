#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Popover content for the menu bar extra.
    struct MenuBarPanel: View {
        @Environment(AppModel.self) private var model
        @Environment(\.appearsActive) private var appearsActive
        @Environment(\.dismiss) private var dismiss
        @Environment(\.openURL) private var openURL
        @Environment(\.openWindow) private var openWindow

        let status: MenuBarStatus
        let mainWindow: MainWindowOpener

        @State private var listHeight: CGFloat = 0

        var body: some View {
            VStack(alignment: .leading, spacing: 0) {
                if case .failed(let notice) = model.phase {
                    MenuBarNote(
                        icon: .warning, title: notice.title,
                        message: notice.message, action: "Try again"
                    ) {
                        Task { await model.start() }
                    }
                } else if let occurrences = status.occurrences {
                    if model.calendars.isEmpty {
                        MenuBarNote(
                            icon: .calendar, title: String(localized: "No calendars"),
                            message: String(localized: "Add a calendar to see events here."),
                            action: "Add calendar"
                        ) {
                            showSettings(.addCalendar)
                        }
                        MenuBarReminders(open: open, openToday: { openDay(model.clock.today) })
                    } else {
                        // Updates in-progress and remaining events every minute.
                        TimelineView(.everyMinute) { timeline in
                            let now = model.clock.now(timeline.date)
                            if let call = status.call {
                                MenuBarJoinRow(call: call, nowMs: now.ms) { join(call) }
                            }
                            ScrollView {
                                MenuBarEventList(
                                    agenda: MenuBarAgenda(
                                        occurrences, nowMs: now.ms,
                                        days: model.menuBar.options.days,
                                        in: model.clock.context),
                                    nowMs: now.ms, open: open, openReminder: open,
                                    openDay: openDay
                                )
                                .onGeometryChange(for: CGFloat.self, of: \.size.height) {
                                    listHeight = $0
                                }
                            }
                            .scrollBounceBehavior(.basedOnSize)
                            .fadesScrollEdges()
                            .scrollIndicatorsFlash(onAppear: true)
                            .frame(height: min(listHeight, Self.mostListHeight))
                        }
                    }
                }
                MenuBarAlertStatus(today: model.clock.today)
                MenuLine().padding(.horizontal, 6)
                MenuBarCommands(
                    updates: model.updates, update: update,
                    openSettings: { showSettings(model.settingsDestination) },
                    openMenuBarSettings: { showSettings(.menuBar) },
                    newEvent: newEvent, openApp: openApp)
            }
            .padding(.vertical, Theme.Space.m)
            .frame(width: 320)
            .background(.dazeCard)
            .dazeLook(model.appearance)
            .onChange(of: appearsActive, initial: true) { _, isOpen in
                guard isOpen else { return }
                status.requests += 1
                // The permission may have changed in System Settings.
                model.alerts.alertsMayHaveChanged()
            }
        }

        /// Maximum scroll view height, leaving vertical headroom for the panel chrome.
        private static var mostListHeight: CGFloat {
            max(300, (NSScreen.main?.visibleFrame.height ?? 0) - 320)
        }

        // MARK: Actions

        private func open(_ occurrence: OccurrenceView) {
            openApp()
            model.show(
                eventID: occurrence.eventId, key: occurrence.key, startMs: occurrence.startMs)
        }

        private func open(_ reminder: ReminderView) {
            openApp()
            model.show(reminder)
        }

        private func openDay(_ day: Day) {
            openApp()
            if day == model.clock.today { model.goToToday() } else { model.go(to: day) }
        }

        private func join(_ call: MenuBarCall) {
            dismiss()
            CallOpener.join(call.conference, openURL: openURL)
        }

        private func newEvent() {
            openApp()
            if model.editorRequest == nil { model.createEvent() }
        }

        private func openApp() {
            dismiss()
            mainWindow.open()
        }

        private func update() {
            dismiss()
            mainWindow.open()
            model.updates.install()
        }

        private func showSettings(_ destination: SettingsDestination) {
            model.settingsDestination = destination
            dismiss()
            NSApp.activate()
            openWindow(id: SettingsView.id)
        }
    }

    // MARK: - Events

    /// Banner row for an active or upcoming joinable call.
    private struct MenuBarJoinRow: View {
        @Environment(AppModel.self) private var model

        let call: MenuBarCall
        let nowMs: Int64
        let join: () -> Void

        var body: some View {
            let occurrence = call.occurrence
            HStack(spacing: Theme.Space.m) {
                CalendarDot(hex: occurrence.color, size: 9)
                VStack(alignment: .leading, spacing: 1) {
                    Text(occurrence.displayTitle)
                        .font(Theme.Typeface.strong)
                        .lineLimit(1)
                    Text(detail)
                        .font(Theme.Typeface.note)
                        .foregroundStyle(.dazeMuted)
                        .lineLimit(1)
                }
                .accessibilityElement(children: .combine)
                Spacer(minLength: 0)
                Button("Join", icon: .video, action: join)
                    .buttonStyle(DazeButtonStyle(kind: .primary, size: .small))
                    .accessibilityLabel("Join \(occurrence.displayTitle)")
            }
            .padding(.leading, 16)
            .padding(.trailing, 12)
            .padding(.vertical, Theme.Space.xs)
            .padding(.bottom, Theme.Space.s)
        }

        /// "Starts in 4 min · Google Meet".
        private var detail: String {
            let occurrence = call.occurrence
            let context = model.clock.context
            guard occurrence.startMs > nowMs else {
                return joined(MenuBarAgenda.time(of: occurrence, nowMs: nowMs, in: context))
            }
            let left = MenuBarNextEvent.timeLeft(
                startMs: occurrence.startMs, nowMs: nowMs, width: .abbreviated,
                locale: context.calendar.locale ?? .current)
            return joined(
                String(
                    localized: "Starts \(left)",
                    comment: "An event’s call can be joined early: Starts in 4 min"))
        }

        private func joined(_ time: String) -> String {
            [time, call.conference.label].compactMap(\.self).joined(separator: " · ")
        }
    }

    private struct MenuBarEventList: View {
        @Environment(AppModel.self) private var model

        let agenda: MenuBarAgenda
        let nowMs: Int64
        let open: (OccurrenceView) -> Void
        let openReminder: (ReminderView) -> Void
        let openDay: (Day) -> Void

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
                    more(agenda.moreToday, on: today)
                }
                MenuBarReminders(open: openReminder, openToday: { openDay(today) })
                ForEach(agenda.later, id: \.day) { later in
                    Group {
                        if later.day == today + 1 {
                            MenuBarHeading(title: "Tomorrow", detail: dayName(later.day, context))
                        } else {
                            MenuBarHeading(
                                title: "\(context.format(later.day, context.style.weekday(.wide)))",
                                detail: context.format(
                                    later.day, context.style.month(.abbreviated).day()))
                        }
                    }
                    .padding(.top, 6)
                    rows(later.events)
                    if later.more > 0 { more(later.more, on: later.day) }
                }
            }
        }

        private func more(_ count: Int, on day: Day) -> some View {
            Button("\(count) more") { openDay(day) }
                .buttonStyle(MenuBarRowStyle(inset: 28))
                .foregroundStyle(.dazeMuted)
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
                        treatment: occurrence.treatment, isBirthday: occurrence.isBirthday)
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
        var detail = ""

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

    /// Overdue and due-today reminders. Recently toggled items remain visible until their
    /// completion commits.
    private struct MenuBarReminders: View {
        @Environment(AppModel.self) private var model

        let open: (ReminderView) -> Void
        let openToday: () -> Void

        var body: some View {
            let entries = MenuBarAgenda.reminders(in: model)
            if !entries.isEmpty {
                VStack(alignment: .leading, spacing: 0) {
                    MenuBarHeading(title: "Reminders")
                    ForEach(entries.prefix(MenuBarAgenda.mostReminders)) { entry in
                        MenuBarReminderRow(entry: entry) { open(entry.reminder) }
                    }
                    let more = entries.count - MenuBarAgenda.mostReminders
                    if more > 0 {
                        Button("\(more) more", action: openToday)
                            .buttonStyle(MenuBarRowStyle(inset: 28))
                            .foregroundStyle(.dazeMuted)
                    }
                }
                .padding(.top, 6)
            }
        }
    }

    private struct MenuBarReminderRow: View {
        @Environment(AppModel.self) private var model

        let entry: ReminderEntry
        let open: () -> Void

        /// Horizontal inset aligning checkboxes with calendar dots in event rows.
        private static let checkInset = 14.0

        var body: some View {
            let look = ReminderLook(entry.reminder, in: model)
            Button(action: open) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(entry.reminder.displayTitle)
                        .font(Theme.Typeface.strong)
                        .strikethrough(look.isDone)
                        .foregroundStyle(look.isDone ? .dazeMuted : .dazeInk)
                        .lineLimit(1)
                    Spacer(minLength: 0)
                    if let note = entry.note(in: model.clock.context) {
                        Text(note)
                            .monospacedDigit()
                            .foregroundStyle(look.isOverdue ? .dazeDanger : .dazeMuted)
                            .fixedSize()
                    }
                }
            }
            .buttonStyle(MenuBarRowStyle(inset: 28))
            // Overlaid outside the row button so checkbox and row taps are handled independently.
            .overlay(alignment: .leading) {
                Button {
                    model.reminders.toggle(entry.reminder)
                } label: {
                    ReminderCheck(hex: entry.reminder.color, isOn: look.isDone)
                        .padding(.leading, Self.checkInset)
                        .padding(.trailing, 7)
                        .frame(maxHeight: .infinity)
                        .contentShape(.rect)
                }
                .buttonStyle(.plain)
            }
            .reminderAccessibility(entry, look: look, open: open)
        }
    }

    private struct MenuBarEventRow: View {
        let title: String
        let time: String
        let color: String
        let treatment: EventTreatment
        let isBirthday: Bool

        var body: some View {
            HStack(alignment: .firstTextBaseline, spacing: 9) {
                CalendarDot(hex: color, size: 9, isHollow: treatment != .normal)
                Text(title)
                    .font(Theme.Typeface.strong)
                    .strikethrough(treatment == .declined)
                    .giftForBirthday(isBirthday)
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
                Button("Open Settings") {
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
            if day == today {
                return String(localized: "at \(time)", comment: "Next alert at 9:00 AM")
            }
            if day == today + 1 { return String(localized: "tomorrow at \(time)") }
            let name = context.format(day, context.style.weekday(.wide))
            return String(localized: "\(name) at \(time)", comment: "Next alert Friday at 9:00 AM")
        }

        /// System Settings deep link for Daze's notification settings.
        private static let settingsURL = Bundle.main.bundleIdentifier.flatMap {
            URL(
                string:
                    "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=\($0)")
        }
    }

    // MARK: - Commands and helpers

    private struct MenuBarCommands: View {
        let updates: UpdateModel
        let update: () -> Void
        let openSettings: () -> Void
        let openMenuBarSettings: () -> Void
        let newEvent: () -> Void
        let openApp: () -> Void

        var body: some View {
            VStack(spacing: 0) {
                if updates.stage == .available, let version = updates.update?.version {
                    command("Update to Daze \(version)", nil, action: update)
                }
                command("New event", "⌘N", action: newEvent)
                    .keyboardShortcut("n")
                command("Open Daze", nil, action: openApp)
                command("Settings", "⌘,", action: openSettings)
                    .keyboardShortcut(",")
                command("Menu bar settings", nil, action: openMenuBarSettings)
                command("Quit Daze", "⌘Q") { NSApp.terminate(nil) }
                    .keyboardShortcut("q")
                    .help("Alerts stop until Daze is reopened")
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
                        RoundedRectangle(cornerRadius: Theme.Radius.menuRow)
                            .fill(.dazeHighlight)
                            .opacity(isHovered || configuration.isPressed ? 1 : 0)
                            .animation(Theme.Motion.hover, value: isHovered)
                    }
                    .contentShape(.rect)
                    .padding(.horizontal, 6)
                    .onHover { isHovered = $0 }
            }
        }
    }

    #if DEBUG
        private struct MenuBarPanelPreview: View {
            @Environment(AppModel.self) private var model
            @State private var status = MenuBarStatus()

            var body: some View {
                MenuBarPanel(status: status, mainWindow: MainWindowOpener())
                    .task(id: MenuBarStatus.Reload(model, status)) { await status.follow(model) }
            }
        }

        #Preview("Menu bar panel") {
            MenuBarPanelPreview().sampleModel()
        }
    #endif
#endif
