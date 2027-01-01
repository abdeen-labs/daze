#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Sidebar panel showing today's agenda, sync alerts, and calendar/settings controls.
    struct AgendaPanel: View {
        @Environment(AppModel.self) private var model
        /// Nil when there are no incomplete reminders.
        @State private var remindersHeading: PinnedHeading?

        var body: some View {
            let context = model.clock.context
            let today = model.clock.today
            let section = Agenda(
                of: model.todaysOccurrences, on: today..<today + 1, always: [today], in: context
            ).sections[0]
            VStack(alignment: .leading, spacing: 0) {
                AgendaHeader(section: section)
                    .padding(.horizontal, Theme.Agenda.margin)
                    .padding(.top, Theme.Agenda.topSpace)
                    .padding(.bottom, Theme.Space.l)
                ScrollViewReader { proxy in
                    ScrollView {
                        VStack(alignment: .leading, spacing: 0) {
                            AgendaDay(section: section)
                            AgendaReminders(
                                day: today,
                                pin: .init(position: $remindersHeading) {
                                    Theme.Motion.run(Theme.Motion.page) {
                                        proxy.scrollTo(
                                            PinnedRemindersHeading.scrollTarget, anchor: .top)
                                    }
                                })
                        }
                        .animatesAgenda()
                        .padding(.bottom, Theme.Space.l)
                    }
                    .scrollBounceBehavior(.basedOnSize)
                    .fadesScrollEdges(bottomLimit: remindersHeading?.edgeFadeLimit ?? 1)
                    // Scroll to reminders opened from search, which may be below the fold.
                    .onChange(of: model.reminders.openDetail) { _, detail in
                        if let detail, detail.anchor == .agenda {
                            Theme.Motion.run(Theme.Motion.page) { proxy.scrollTo(detail.entryID) }
                        }
                    }
                }
                if let attention = model.sync.state.attention.first {
                    SyncAttentionRow(attention: attention)
                        .padding(.vertical, Theme.Space.s)
                        .transition(.opacity)
                }
                AgendaFooter()
            }
            .motion(Theme.Motion.slide, value: model.sync.state.attention.isEmpty)
            .padding(.horizontal, Theme.Agenda.margin)
            .frame(width: Theme.Agenda.width)
            .frame(maxHeight: .infinity, alignment: .top)
            .background {
                UnevenRoundedRectangle(
                    bottomTrailingRadius: Theme.Radius.window, topTrailingRadius: Theme.Radius.window
                )
                .fill(.dazeToday)
                .movesWindow()
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Today")
        }
    }

    /// Two-line date header ("Wednesday,\nJanuary 13") with the current agenda status.
    private struct AgendaHeader: View {
        @Environment(AppModel.self) private var model

        let section: Agenda.Section

        var body: some View {
            let context = model.clock.context
            VStack(alignment: .leading, spacing: Theme.Space.s) {
                Button {
                    model.goToToday()
                } label: {
                    VStack(alignment: .leading, spacing: -2) {
                        Text("\(context.format(section.day, context.style.weekday(.wide))),",
                            comment: "Weekday shown above the date.")
                        Text(context.format(section.day, context.style.month(.wide).day()))
                    }
                    .font(Theme.Typeface.agendaTitle)
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
                    .contentShape(.rect)
                }
                .buttonStyle(.plain)
                .help("Go to today")
                TimelineView(.everyMinute) { timeline in
                    let status = AgendaStatus(
                        of: section.rows, nowMs: model.clock.now(timeline.date).ms)
                    self.status(status, in: context)
                        .font(Theme.Typeface.text(14, .semibold))
                        .foregroundStyle(.dazeAccent)
                        .lineLimit(2)
                }
            }
        }

        /// Shows the due reminder count when today has no remaining events.
        private func status(_ status: AgendaStatus, in context: DateContext) -> Text {
            let count = model.reminders.today.count
            guard count > 0, status == .nothing || status == .nothingElse else {
                return Text(status.wording(in: context))
            }
            return Text("^[\(count) reminder](inflect: true) due", comment: "Status of today’s agenda.")
        }
    }

    private struct AgendaFooter: View {
        @Environment(AppModel.self) private var model
        @Environment(\.openWindow) private var openWindow
        @State private var showsCalendars = false

        var body: some View {
            HStack(spacing: 0) {
                Button {
                    showsCalendars.toggle()
                } label: {
                    HStack(spacing: Theme.Space.m) {
                        dots
                        Text("Calendars")
                        if needsAttention {
                            Icon(.alert, size: 16)
                                .foregroundStyle(.dazeDanger)
                                .accessibilityLabel("A calendar needs attention")
                        }
                    }
                    .foregroundStyle(.dazeInk)
                    .padding(.trailing, 3)
                    .background {
                        Pill().fill(.dazeInk.opacity(showsCalendars ? 0.09 : 0))
                            .padding(.horizontal, -11).padding(.vertical, -9)
                            .animation(Theme.Motion.hover, value: showsCalendars)
                    }
                }
                .buttonStyle(.dazeQuiet)
                .floating(isPresented: $showsCalendars) {
                    CalendarsCard { showsCalendars = false }
                }
                Spacer()
                Button("Settings", icon: .settings) {
                    model.settingsDestination = .general
                    openWindow(id: SettingsView.id)
                }
                .buttonStyle(.dazeIcon)
                .help("Settings")
            }
            .frame(height: 58)
        }

        /// Overlapping color dots for visible calendars.
        private var dots: some View {
            HStack(spacing: -4) {
                ForEach(model.calendars.filter(\.visible).prefix(6), id: \.id) { calendar in
                    CalendarDot(hex: calendar.color, size: 12)
                        .padding(1)
                        .background(.dazeToday, in: .circle)
                        .transition(.grow)
                }
            }
            .motion(Theme.Motion.slide, value: model.calendars.filter(\.visible).map(\.id))
        }

        private var needsAttention: Bool {
            model.google.accounts.contains {
                model.google.state(of: $0).needsAttention
                    || model.google.problemCount(ofAccount: $0.id) > 0
            } || model.calendars.contains { $0.link?.lastError != nil }
        }
    }

    extension View {
        /// Enables window dragging and double-click zoom, matching standard title bar behavior.
        func movesWindow() -> some View {
            contentShape(.rect)
                .gesture(WindowDragGesture())
                .allowsWindowActivationEvents()
                .onTapGesture(count: 2) { NSApp.keyWindow?.performZoom(nil) }
        }
    }
#endif
