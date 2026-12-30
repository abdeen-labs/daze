#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// iOS month view: compact day tiles with a selected-day event list (beside or below), or
    /// full-sized event cells on wide screens.
    struct PhoneMonthView: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.verticalSizeClass) private var height
        @ScaledMetric(relativeTo: .headline) private var tile = Theme.Phone.monthTile
        @State private var shortHeight: CGFloat = 0

        var body: some View {
            let position = phone.position
            let context = model.clock.context
            Group {
                if height == .compact {
                    HStack(alignment: .top, spacing: 0) {
                        VStack(spacing: 0) {
                            WeekdayNames(isWide: false)
                            tiles(height: shortHeight / 6 - Theme.Phone.monthGap)
                                .frame(maxHeight: .infinity, alignment: .top)
                                .onGeometryChange(for: CGFloat.self, of: \.size.height) {
                                    shortHeight = $0
                                }
                        }
                        SelectedDayEvents()
                    }
                } else if position.isWide {
                    VStack(spacing: 0) {
                        WeekdayNames(isWide: true)
                        DayPager(position: position, context: context) { WideMonthPage(first: $0) }
                    }
                } else {
                    let tile = min(tile, 72)
                    VStack(spacing: 0) {
                        WeekdayNames(isWide: false)
                        tiles(height: tile).frame(height: 6 * (tile + Theme.Phone.monthGap))
                        SelectedDayEvents()
                    }
                }
            }
            .id(position.isWide)
        }

        private func tiles(height: CGFloat) -> some View {
            DayPager(position: phone.position, context: model.clock.context) {
                CompactMonthPage(first: $0, tile: max(0, height))
            }
            // Cap Dynamic Type at the pager level so 7-column cell measurements stay consistent.
            .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
        }
    }

    private struct WeekdayNames: View {
        @Environment(AppModel.self) private var model

        let isWide: Bool

        var body: some View {
            let calendar = model.clock.context.calendar
            let names =
                isWide
                ? calendar.shortStandaloneWeekdaySymbols
                : calendar.veryShortStandaloneWeekdaySymbols
            HStack(spacing: 0) {
                ForEach(0..<7, id: \.self) { column in
                    Text(names[(calendar.firstWeekday - 1 + column) % 7])
                        .frame(maxWidth: .infinity)
                }
            }
            .font(Theme.Typeface.text(10, .semibold, relativeTo: .caption))
            .foregroundStyle(.dazeMuted)
            .dynamicTypeSize(...DynamicTypeSize.accessibility1)
            .padding(.horizontal, CompactMonthPage.margin)
            .padding(.bottom, Theme.Space.s)
            .accessibilityHidden(true)
        }
    }

    // MARK: - Compact tiles

    private struct CompactMonthPage: View {
        static let margin: CGFloat = 12

        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        let first: Day
        let tile: CGFloat

        var body: some View {
            let context = model.clock.context
            let month = PhoneMonth(containing: first, in: context)
            let events = Dictionary(
                uniqueKeysWithValues: Agenda(of: model.occurrences, on: month.days, in: context)
                    .sections.map { ($0.day, $0.rows) })
            let reminders = Dictionary(grouping: model.reminderEntries, by: \.day)
            VStack(spacing: Theme.Phone.monthGap) {
                ForEach(month.weekStarts) { week in
                    HStack(spacing: Theme.Phone.monthGap) {
                        ForEach(week..<week + 7) { day in
                            DayTile(
                                day: day, events: events[day] ?? [],
                                reminders: reminders[day] ?? [],
                                isInMonth: month.month.contains(day),
                                isToday: day == model.clock.today,
                                isSelected: day == phone.position.day, isLow: tile < 52)
                        }
                    }
                    .frame(height: tile)
                }
            }
            .padding(.horizontal, Self.margin)
        }
    }

    private struct DayTile: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        let day: Day
        let events: [Agenda.Row]
        let reminders: [ReminderEntry]
        let isInMonth: Bool
        let isToday: Bool
        let isSelected: Bool
        /// Compact tile height with tighter vertical spacing.
        let isLow: Bool

        var body: some View {
            let context = model.clock.context
            let number = context.format(day, context.style.day())
            // Avoid highlighting overflow days shared with adjacent month pages.
            let isSelected = isSelected && isInMonth
            Button {
                // Tapping a leading/trailing month day navigates to its page.
                isInMonth ? phone.select(day) : phone.go(to: day)
            } label: {
                VStack(spacing: isLow ? 0 : Theme.Space.xs) {
                    Text(number)
                        .font(Theme.Typeface.heading(14, relativeTo: .headline))
                        .foregroundStyle(
                            isSelected ? .dazeOnAccent : isInMonth ? .dazeInk : .dazeFaint)
                    if isInMonth {
                        EventMarks(
                            events: events, reminders: reminders.filter { !$0.reminder.isCompleted },
                            limit: isLow ? 2 : 3)
                    }
                }
                .padding(.top, isLow ? 2 : 7)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                .background {
                    let shape = RoundedRectangle(cornerRadius: Theme.Radius.lane)
                    if isSelected {
                        shape.fill(.dazeAccent)
                    } else if isInMonth {
                        shape.fill(isToday ? .dazeToday : .dazeLane)
                        if isToday { shape.strokeBorder(.dazeAccent, lineWidth: 2) }
                    }
                }
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityShowsLargeContentViewer { Text(number) }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(PhoneDayWording.name(of: day, isToday: isToday, in: context))
            .accessibilityValue(
                PhoneDayWording.count(events.count, reminders: reminders.count))
            .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : .isButton)
            .accessibilityAction { phone.go(to: day) }
            .accessibilityAction(named: "New event") { model.createEvent(on: day) }
        }
    }

    /// Color indicator bars representing a day's upcoming events, and circles for reminders.
    private struct EventMarks: View {
        /// Staggered bar offsets and widths within the indicator stack.
        private static let places: [(indent: CGFloat, width: CGFloat)] = [(0, 26), (5, 18), (0, 21)]

        @Environment(\.colorScheme) private var colorScheme
        @Environment(\.colorSchemeContrast) private var contrast

        let events: [Agenda.Row]
        let reminders: [ReminderEntry]
        let limit: Int

        var body: some View {
            let shown = events.filter { $0.occurrence.treatment != .declined }
            // The circles take the last line.
            let bars = reminders.isEmpty ? limit : limit - 1
            VStack(alignment: .leading, spacing: 2) {
                ForEach(Array(zip(shown, Self.places.prefix(bars))), id: \.0.id) { row, place in
                    Pill()
                        .fill(EventPalette(hex: row.occurrence.color, colorScheme, contrast).fill.color)
                        .frame(width: place.width, height: 5)
                        .padding(.leading, place.indent)
                }
                if !reminders.isEmpty {
                    HStack(spacing: 2) {
                        ForEach(reminders.prefix(3)) { entry in
                            Circle()
                                .strokeBorder(
                                    EventPalette(hex: entry.reminder.color, colorScheme, contrast)
                                        .mark.color, lineWidth: 1.5)
                                .frame(width: 7, height: 7)
                        }
                    }
                }
            }
            .frame(width: Self.places[0].width, alignment: .leading)
        }
    }

    private struct SelectedDayEvents: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        var body: some View {
            let day = phone.position.day
            let context = model.clock.context
            let rows =
                Agenda(of: model.occurrences, on: day..<day + 1, in: context).sections.first?.rows
                ?? []
            let reminders = AgendaReminders.dated(on: day, in: model)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: Theme.Space.s) {
                    Text(context.shortName(of: day))
                        .font(Theme.Typeface.heading(18, relativeTo: .title3))
                        .accessibilityAddTraits(.isHeader)
                        .padding(.leading, Theme.Space.xs)
                        .padding(.bottom, Theme.Space.xs)
                    if rows.isEmpty && reminders.isEmpty {
                        Text("No events")
                            .foregroundStyle(.dazeMuted)
                            .padding(.leading, Theme.Space.xs)
                    }
                    ForEach(rows) { PhoneEventBar(row: $0) }
                    ForEach(reminders) { entry in
                        ReminderRow(entry: entry, anchor: .list(day: day)) {
                            phone.open(entry.reminder)
                        }
                    }
                }
                .padding(.horizontal, Theme.Space.xl)
                .padding(.top, Theme.Space.l)
                .padding(.bottom, Theme.Space.l)
            }
            .gesture(SidewaysSwipe())
            // Reset scroll position when switching selected day.
            .id(day)
        }
    }

    // MARK: - Wide tiles

    private struct WideMonthPage: View {
        @Environment(AppModel.self) private var model
        @ScaledMetric(relativeTo: .subheadline) private var line = Theme.Month.line
        @State private var height: CGFloat = 0

        let first: Day

        var body: some View {
            let context = model.clock.context
            let grid = MonthGrid(containing: first, in: context)
            let entries = model.reminderEntries
            let items =
                model.occurrences.map { LayoutItem($0, in: context) }
                + entries.map { LayoutItem($0, in: context) }
            let occurrences = Dictionary(
                model.occurrences.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            let reminders = Dictionary(
                entries.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            let metrics = WeekRowMetrics(
                header: 26, line: line, spacing: Theme.Month.lineSpacing)
            VStack(spacing: 0) {
                ForEach(grid.weekStarts) { start in
                    WideWeekRow(
                        week: WeekLayout(start: start, items: items), month: grid.month,
                        metrics: metrics,
                        lines: metrics.lines(inHeight: height / CGFloat(grid.weekStarts.count)),
                        occurrences: occurrences, reminders: reminders)
                }
            }
            .onGeometryChange(for: CGFloat.self, of: \.size.height) { height = $0 }
            .padding(.horizontal, CompactMonthPage.margin)
            // Cap Dynamic Type in wide month cells; day and agenda views support larger text.
            .dynamicTypeSize(...DynamicTypeSize.xLarge)
        }
    }

    private struct WideWeekRow: View {
        @Environment(PhoneCalendar.self) private var phone

        let week: WeekLayout
        let month: Range<Day>
        let metrics: WeekRowMetrics
        let lines: Int
        let occurrences: [String: OccurrenceView]
        let reminders: [String: ReminderEntry]

        var body: some View {
            let fitted = week.fitted(lines: lines)
            WeekRowLayout(metrics: metrics, lineInset: Theme.Phone.monthGap / 2 + 3) {
                ForEach(week.days) { day in
                    WideDayTile(
                        day: day, isInMonth: month.contains(day),
                        eventCount: week.occurrenceIDs(on: day).count { occurrences[$0] != nil },
                        reminderCount: week.occurrenceIDs(on: day).count { reminders[$0] != nil },
                        headerHeight: metrics.header)
                        .weekSlot(.day(week.start.distance(to: day)))
                }
                ForEach(fitted.segments) { segment in
                    if let occurrence = occurrences[segment.id] {
                        PhoneEventChip(occurrence: occurrence, segment: segment)
                            .opacity(isOutside(segment) ? Theme.Month.outsideOpacity : 1)
                            .weekSlot(segment.slot)
                    } else if let entry = reminders[segment.id] {
                        CalendarReminder(entry: entry)
                            .opacity(isOutside(segment) ? Theme.Month.outsideOpacity : 1)
                            .weekSlot(segment.slot)
                    }
                }
                ForEach(week.days) { day in
                    let column = week.start.distance(to: day)
                    if fitted.hiddenCounts[column] > 0 {
                        PhoneMoreButton(count: fitted.hiddenCounts[column]) { phone.openDay(day) }
                            .weekSlot(
                                .line(
                                    lines - 1, columns: column...column, flushLeading: false,
                                    flushTrailing: false))
                    }
                }
            }
            .clipped()
            .accessibilityElement(children: .contain)
        }

        private func isOutside(_ segment: WeekLayout.Segment) -> Bool {
            !segment.columns.contains { month.contains(week.start + $0) }
        }
    }

    private struct WideDayTile: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        let day: Day
        let isInMonth: Bool
        let eventCount: Int
        let reminderCount: Int
        let headerHeight: CGFloat

        var body: some View {
            let context = model.clock.context
            let isToday = day == model.clock.today
            let shape = RoundedRectangle(cornerRadius: Theme.Radius.field)
            shape
                .fill(isToday ? .dazeToday : .dazeLane)
                .opacity(isInMonth || isToday ? 1 : 0.5)
                .overlay {
                    if day == phone.position.day { shape.strokeBorder(.dazeAccent, lineWidth: 2) }
                }
                .padding(Theme.Phone.monthGap / 2)
                .overlay(alignment: .topLeading) {
                    Text(context.format(day, context.style.day()))
                        .font(Theme.Typeface.heading(13, relativeTo: .headline))
                        .foregroundStyle(isToday ? .dazeAccent : isInMonth ? .dazeInk : .dazeFaint)
                        .padding(.leading, 11)
                        .frame(height: headerHeight)
                }
                .contentShape(.rect)
                .onTapGesture { phone.openDay(day) }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(PhoneDayWording.name(of: day, isToday: isToday, in: context))
                .accessibilityValue(PhoneDayWording.count(eventCount, reminders: reminderCount))
                .accessibilityAddTraits(.isButton)
                .accessibilityAction { phone.openDay(day) }
                .accessibilityAction(named: "New event") { model.createEvent(on: day) }
        }
    }
#endif
