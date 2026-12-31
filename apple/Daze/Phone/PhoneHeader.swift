#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// Top iOS header with the period date-picker button, search button, calendars/settings button,
    /// and optional status subtitle.
    struct PhoneHeader: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.verticalSizeClass) private var height
        @State private var picksDay = false

        var body: some View {
            let isShort = height == .compact
            VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                HStack(spacing: Theme.Space.m) {
                    title(isShort: isShort)
                    Spacer(minLength: 0)
                    if isShort { PhoneDock(isInHeader: true) }
                    Button("Search events", icon: .search) { phone.sheet = .search }
                    Button("Calendars and settings", icon: .settings) { phone.sheet = .calendars }
                        .overlay(alignment: .topTrailing) { attention }
                        .accessibilityValue(
                            needsAttention ? Text("Needs attention") : Text(verbatim: ""))
                }
                .buttonStyle(
                    DazeButtonStyle(
                        kind: .secondary, size: isShort ? .small : .regular, isIcon: true))
                .dynamicTypeSize(...DynamicTypeSize.accessibility2)
                if !isShort, [.day, .agenda].contains(phone.position.mode) { PhoneStatus() }
            }
            .padding(.leading, 22)
            .padding(.trailing, Theme.Space.xl)
            .padding(.top, Theme.Space.s)
            .padding(.bottom, isShort ? Theme.Space.s : Theme.Space.l)
        }

        private func title(isShort: Bool) -> some View {
            let context = model.clock.context
            let title = phone.position.title(today: model.clock.today, in: context)
            return Button {
                picksDay = true
            } label: {
                Text(title)
                    .contentTransition(.opacity)
                    .motion(Theme.Motion.slide, value: title)
                    .font(isShort ? Theme.Typeface.page : Theme.Typeface.phoneTitle)
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
                    .contentShape(.rect)
            }
            .buttonStyle(PressStyle())
            .accessibilityAddTraits(.isHeader)
            .accessibilityHint("Choose a date")
            .floating(isPresented: $picksDay) {
                DayPicker(
                    context: context, today: model.clock.today, selection: phone.position.day
                ) { day in
                    picksDay = false
                    phone.go(to: day)
                }
            }
        }

        @ViewBuilder private var attention: some View {
            if needsAttention {
                Circle()
                    .fill(.dazeDanger)
                    .frame(width: 11, height: 11)
                    .padding(2.5)
                    .background(.dazeWindow, in: .circle)
                    .offset(x: 1, y: -1)
                    .accessibilityHidden(true)
            }
        }

        private var needsAttention: Bool {
            !model.google.problems.isEmpty || !model.sync.state.attention.isEmpty
                || model.google.accounts.contains { model.google.state(of: $0).needsAttention }
                || model.calendars.contains { $0.link?.lastError != nil }
        }
    }

    /// Subtitle below the day heading: live agenda status for today, or month name for other days.
    private struct PhoneStatus: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        var body: some View {
            let context = model.clock.context
            let today = model.clock.today
            Group {
                if phone.position.day == today {
                    let rows = Agenda(
                        of: model.todaysOccurrences, on: today..<today + 1, always: [today],
                        in: context
                    ).sections[0].rows
                    TimelineView(.everyMinute) { timeline in
                        let status = AgendaStatus(
                            of: rows, nowMs: model.clock.now(timeline.date).ms)
                        Text(status.wording(in: context)).foregroundStyle(.dazeAccent)
                    }
                } else {
                    Text(phone.position.subtitle(today: today, in: context))
                        .foregroundStyle(.dazeMuted)
                }
            }
            .font(Theme.Typeface.text(12, .semibold, relativeTo: .subheadline))
            .lineLimit(2)
        }
    }
#endif
