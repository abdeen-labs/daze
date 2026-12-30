#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// The side of the window: today, what is on, and the way to the calendars and settings.
    struct AgendaPanel: View {
        @Environment(AppModel.self) private var model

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
                ScrollView {
                    AgendaDay(section: section)
                        .padding(.bottom, Theme.Space.l)
                }
                .scrollBounceBehavior(.basedOnSize)
                if let attention = model.sync.state.attention.first {
                    SyncAttentionRow(attention: attention)
                        .padding(.vertical, Theme.Space.s)
                }
                AgendaFooter()
            }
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

    /// "Wednesday, January 13" on two lines, and what is next.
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
                            comment: "The weekday, on the line above the date.")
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
                    Text(status.wording(in: context))
                        .font(Theme.Typeface.text(14, .semibold))
                        .foregroundStyle(.dazeAccent)
                        .lineLimit(2)
                }
            }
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
                    .background { if showsCalendars { Pill().fill(.dazeInk.opacity(0.09)).padding(.horizontal, -11).padding(.vertical, -9) } }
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

        /// The colors of the calendars that are shown, each over the end of the one before.
        private var dots: some View {
            HStack(spacing: -4) {
                ForEach(model.calendars.filter(\.visible).prefix(6), id: \.id) { calendar in
                    CalendarDot(hex: calendar.color, size: 12)
                        .padding(1)
                        .background(.dazeToday, in: .circle)
                }
            }
        }

        private var needsAttention: Bool {
            model.google.accounts.contains {
                model.google.state(of: $0).needsAttention
                    || model.google.problemCount(ofAccount: $0.id) > 0
            } || model.calendars.contains { $0.link?.lastError != nil }
        }
    }

    extension View {
        /// Dragging this moves the window, and a double-click zooms it, as on any title bar.
        func movesWindow() -> some View {
            contentShape(.rect)
                .gesture(WindowDragGesture())
                .allowsWindowActivationEvents()
                .onTapGesture(count: 2) { NSApp.keyWindow?.performZoom(nil) }
        }
    }
#endif
