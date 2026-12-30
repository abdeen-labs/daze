#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// The month: small tiles with the chosen day's events below them, or beside them on a short
    /// screen. Where there is room, large tiles with the events in them.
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
            // Seven columns have no room for larger numbers. Set out here, so that it holds for
            // the measurements in the cells too.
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

    // MARK: - The small tiles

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
            VStack(spacing: Theme.Phone.monthGap) {
                ForEach(month.weekStarts) { week in
                    HStack(spacing: Theme.Phone.monthGap) {
                        ForEach(week..<week + 7) { day in
                            DayTile(
                                day: day, events: events[day] ?? [],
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
        let isInMonth: Bool
        let isToday: Bool
        let isSelected: Bool
        /// There is less room above and below the number.
        let isLow: Bool

        var body: some View {
            let context = model.clock.context
            let number = context.format(day, context.style.day())
            // Pages beside this one can have the same day at their edges.
            let isSelected = isSelected && isInMonth
            Button {
                // A day at the edge belongs to the next page.
                isInMonth ? phone.select(day) : phone.go(to: day)
            } label: {
                VStack(spacing: isLow ? 0 : Theme.Space.xs) {
                    Text(number)
                        .font(Theme.Typeface.heading(14, relativeTo: .headline))
                        .foregroundStyle(
                            isSelected ? .dazeOnAccent : isInMonth ? .dazeInk : .dazeFaint)
                    if isInMonth { EventMarks(events: events, limit: isLow ? 2 : 3) }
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
            .accessibilityValue(PhoneDayWording.count(events.count))
            .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : .isButton)
            .accessibilityAction { phone.go(to: day) }
            .accessibilityAction(named: "New event") { model.createEvent(on: day) }
        }
    }

    /// A day's first events as short lines in their colors.
    private struct EventMarks: View {
        /// Where each line is, in a box as wide as the first one.
        private static let places: [(indent: CGFloat, width: CGFloat)] = [(0, 26), (5, 18), (0, 21)]

        @Environment(\.colorScheme) private var colorScheme
        @Environment(\.colorSchemeContrast) private var contrast

        let events: [Agenda.Row]
        let limit: Int

        var body: some View {
            let shown = events.filter { $0.occurrence.treatment != .declined }
            VStack(alignment: .leading, spacing: 2) {
                ForEach(Array(zip(shown, Self.places.prefix(limit))), id: \.0.id) { row, place in
                    Pill()
                        .fill(EventPalette(hex: row.occurrence.color, colorScheme, contrast).fill.color)
                        .frame(width: place.width, height: 5)
                        .padding(.leading, place.indent)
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
            ScrollView {
                LazyVStack(alignment: .leading, spacing: Theme.Space.s) {
                    Text(context.shortName(of: day))
                        .font(Theme.Typeface.heading(18, relativeTo: .title3))
                        .accessibilityAddTraits(.isHeader)
                        .padding(.leading, Theme.Space.xs)
                        .padding(.bottom, Theme.Space.xs)
                    if rows.isEmpty {
                        Text("No events")
                            .foregroundStyle(.dazeMuted)
                            .padding(.leading, Theme.Space.xs)
                    }
                    ForEach(rows) { PhoneEventBar(row: $0) }
                }
                .padding(.horizontal, Theme.Space.xl)
                .padding(.top, Theme.Space.l)
                .padding(.bottom, Theme.Space.l)
            }
            .gesture(SidewaysSwipe())
            // Another day starts from its top.
            .id(day)
        }
    }

    // MARK: - The large tiles

    private struct WideMonthPage: View {
        @Environment(AppModel.self) private var model
        @ScaledMetric(relativeTo: .subheadline) private var line = Theme.Month.line
        @State private var height: CGFloat = 0

        let first: Day

        var body: some View {
            let context = model.clock.context
            let grid = MonthGrid(containing: first, in: context)
            let items = model.occurrences.map { LayoutItem($0, in: context) }
            let occurrences = Dictionary(
                model.occurrences.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            let metrics = WeekRowMetrics(
                header: 26, line: line, spacing: Theme.Month.lineSpacing)
            VStack(spacing: 0) {
                ForEach(grid.weekStarts) { start in
                    WideWeekRow(
                        week: WeekLayout(start: start, items: items), month: grid.month,
                        metrics: metrics,
                        lines: metrics.lines(inHeight: height / CGFloat(grid.weekStarts.count)),
                        occurrences: occurrences)
                }
            }
            .onGeometryChange(for: CGFloat.self, of: \.size.height) { height = $0 }
            .padding(.horizontal, CompactMonthPage.margin)
            // Day view and the list show the same events at any size.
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

        var body: some View {
            let fitted = week.fitted(lines: lines)
            WeekRowLayout(metrics: metrics, lineInset: Theme.Phone.monthGap / 2 + 3) {
                ForEach(week.days) { day in
                    WideDayTile(
                        day: day, isInMonth: month.contains(day),
                        eventCount: week.occurrenceIDs(on: day).count,
                        headerHeight: metrics.header)
                        .weekSlot(.day(week.start.distance(to: day)))
                }
                ForEach(fitted.segments) { segment in
                    if let occurrence = occurrences[segment.id] {
                        PhoneEventChip(occurrence: occurrence, segment: segment)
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
                .accessibilityValue(PhoneDayWording.count(eventCount))
                .accessibilityAddTraits(.isButton)
                .accessibilityAction { phone.openDay(day) }
                .accessibilityAction(named: "New event") { model.createEvent(on: day) }
        }
    }
#endif
