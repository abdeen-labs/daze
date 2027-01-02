#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// iOS month view in portrait: short rows of days marked with dots, above the selected day's
    /// events.
    struct PhoneMonthDays: View {
        @Environment(PhoneCalendar.self) private var phone
        @ScaledMetric(relativeTo: .headline) private var row = Theme.Phone.monthRow

        /// Height shared by the grid and the list.
        let height: CGFloat

        var body: some View {
            // Large text and small screens still leave room for the list.
            let grid = min(row * CGFloat(MonthScroll.rows), height * 0.6)
            VStack(spacing: 0) {
                MonthDayGrid()
                    .dynamicTypeSize(...DynamicTypeSize.xxLarge)
                    .frame(height: grid)
                SelectedDayList(day: phone.position.day)
            }
            .onChange(of: grid / max(height, 1), initial: true) { _, share in
                phone.monthGridShare = share
            }
        }
    }

    private struct MonthDayGrid: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        var body: some View {
            let context = model.clock.context
            let entries = model.reminderEntries
            let items =
                model.occurrences.map { LayoutItem($0, in: context) }
                + entries.map { LayoutItem($0, in: context) }
            let occurrences = Dictionary(
                model.occurrences.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            let reminders = Dictionary(
                entries.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            let month = MonthScroll.month(at: phone.monthTop)
            let selected = phone.position.day
            WeekScroller(
                top: phone.monthTop, requests: phone.revealRequests, onScroll: phone.scrolled,
                monthsToRestOn: context
            ) { start, _ in
                let week = WeekLayout(start: start, items: items)
                HStack(spacing: 0) {
                    ForEach(week.days) { day in
                        let ids = week.occurrenceIDs(on: day)
                        MonthDayTile(
                            day: day, isInMonth: day.firstOfMonth == month,
                            isToday: day == model.clock.today, isSelected: day == selected,
                            events: ids.compactMap { occurrences[$0] },
                            reminders: ids.compactMap { reminders[$0]?.reminder })
                    }
                }
                .padding(.horizontal, Theme.Phone.monthMargin)
                .motion(Theme.Motion.slide, value: month)
                .accessibilityElement(children: .contain)
            }
            .sensoryFeedback(.selection, trigger: selected)
        }
    }

    private struct MonthDayTile: View {
        /// Dots that fit in a tile on the narrowest iPhone.
        private static let maxDots = 4

        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.colorScheme) private var colorScheme
        @Environment(\.colorSchemeContrast) private var contrast

        let day: Day
        let isInMonth: Bool
        let isToday: Bool
        let isSelected: Bool
        let events: [OccurrenceView]
        let reminders: [ReminderView]

        var body: some View {
            let context = model.clock.context
            let shape = RoundedRectangle(cornerRadius: Theme.Radius.field)
            let colors =
                events.filter { $0.treatment != .declined }.map(\.color)
                + reminders.filter { !model.reminders.isCompleted($0) }.map(\.color)
            VStack(spacing: Theme.Space.xs) {
                Text(context.format(day, context.style.day()))
                    .font(Theme.Typeface.heading(14, relativeTo: .headline))
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
                    .foregroundStyle(
                        isSelected ? .dazeOnAccent : isToday ? .dazeAccent : isInMonth ? .dazeInk : .dazeFaint)
                HStack(spacing: 3) {
                    ForEach(Array(colors.prefix(Self.maxDots).enumerated()), id: \.offset) { _, hex in
                        let mark = EventPalette(hex: hex, colorScheme, contrast).mark.color
                        Circle()
                            .fill(isSelected ? AnyShapeStyle(.dazeOnAccent) : AnyShapeStyle(mark))
                            .frame(width: 5, height: 5)
                    }
                }
                .frame(height: 5)
                .opacity(isInMonth || isSelected ? 1 : Theme.Month.outsideOpacity)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background {
                shape.fill(isSelected ? .dazeAccent : isToday ? .dazeToday : .dazeLane)
                    .opacity(isInMonth || isToday || isSelected ? 1 : 0.5)
            }
            .padding(Theme.Phone.monthGap / 2)
            .contentShape(.rect)
            .onTapGesture(perform: tap)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(PhoneDayWording.name(of: day, isToday: isToday, in: context))
            .accessibilityValue(PhoneDayWording.count(events.count, reminders: reminders.count))
            .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : .isButton)
            .accessibilityAction(.default, tap)
            .accessibilityAction(named: "Open day") { phone.openDay(day) }
            .accessibilityAction(named: "New event") { model.createEvent(on: day) }
        }

        private func tap() {
            if isSelected { phone.openDay(day) } else { phone.select(day) }
        }
    }

    /// Events and reminders of the day selected in the grid.
    private struct SelectedDayList: View {
        @Environment(AppModel.self) private var model

        let day: Day

        var body: some View {
            let context = model.clock.context
            let agenda = Agenda(
                of: model.occurrences.mayTouch(day..<day + 1, in: context), on: day..<day + 1,
                always: [day], in: context)
            ScrollViewReader { proxy in
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(agenda.sections) { section in
                            PhoneAgendaSection(
                                section: section, isFirstOfMonth: true,
                                hasReminders: model.reminderEntries.contains { $0.day == day })
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .animatesAgenda()
                    .padding(.horizontal, 10)
                    .padding(.bottom, Theme.Space.xl)
                }
                .fadesScrollEdges(.top)
                .onOpenRow { row in Theme.Motion.run(Theme.Motion.slide) { proxy.scrollTo(row.id) } }
            }
            // Each day opens at the top of its list.
            .id(day)
            .onChange(of: day) { closeRows() }
            .onDisappear { closeRows() }
        }

        private func closeRows() {
            model.openDetail = nil
            model.reminders.openDetail = nil
        }
    }
#endif
