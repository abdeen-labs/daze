#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// Top iOS header: the shown month, which opens a date picker, then Today while it is off screen,
    /// search, and calendars and settings.
    struct PhoneHeader: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.verticalSizeClass) private var height

        var body: some View {
            let isShort = height == .compact
            HStack(spacing: Theme.Space.m) {
                PhoneHeaderTitle(isShort: isShort)
                    .frame(maxWidth: .infinity, alignment: .leading)
                today
                if isShort { PhoneDock(isInHeader: true) }
                Button("Search events", icon: .search) { phone.sheet = .search }
                    .buttonStyle(iconStyle)
                Button("Calendars and settings", icon: .settings) { phone.sheet = .calendars }
                    .buttonStyle(iconStyle)
                    .overlay(alignment: .topTrailing) { attention }
                    .accessibilityValue(
                        needsAttention ? Text("Needs attention") : Text(verbatim: ""))
            }
            .dynamicTypeSize(...DynamicTypeSize.accessibility2)
            .padding(.leading, 22)
            .padding(.trailing, Theme.Space.xl)
            .padding(.top, Theme.Space.s)
            .padding(.bottom, isShort ? Theme.Space.s : Theme.Space.l)
        }

        private var size: ControlExtent { height == .compact ? .small : .regular }

        private var iconStyle: DazeButtonStyle {
            DazeButtonStyle(kind: .secondary, size: size, isIcon: true)
        }

        private var today: some View {
            ZStack {
                if !phone.showsToday {
                    Button("Today") { phone.goToToday() }
                        .buttonStyle(DazeButtonStyle(kind: .secondary, size: size))
                        .fixedSize()
                        // Leaves room for the title, like the icons beside it.
                        .dynamicTypeSize(...DynamicTypeSize.xLarge)
                        .transition(.grow)
                }
            }
            .motion(Theme.Motion.slide, value: phone.showsToday)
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

    /// The shown month, shortened when the buttons leave no room for its full name.
    private struct PhoneHeaderTitle: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @State private var picksDay = false

        let isShort: Bool

        var body: some View {
            let context = model.clock.context
            let titles = phone.position.titles(today: model.clock.today, in: context)
            Button {
                picksDay = true
            } label: {
                ViewThatFits(in: .horizontal) {
                    // By position: a month such as May has the same full and short name.
                    ForEach(titles.indices, id: \.self) { index in
                        let title = titles[index]
                        HStack(spacing: Theme.Space.xs) {
                            Text(title)
                                .lineLimit(1)
                                .minimumScaleFactor(0.5)
                            Icon(.down, size: isShort ? 16 : 20)
                                .foregroundStyle(.dazeMuted)
                        }
                    }
                }
                .font(isShort ? Theme.Typeface.page : Theme.Typeface.phoneMonth)
                .contentTransition(.opacity)
                .motion(Theme.Motion.slide, value: titles)
                .contentShape(.rect)
            }
            .buttonStyle(PressStyle())
            .accessibilityLabel(titles[0])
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
    }
#endif
