#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// The month: a small grid with the chosen day's events below it, or, where it is wide
    /// enough, a grid with the events in it.
    struct PhoneMonthView: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @ScaledMetric(relativeTo: .body) private var rowHeight: CGFloat = 46

        var body: some View {
            let position = phone.position
            let context = model.clock.context
            VStack(spacing: 0) {
                WeekdayNames(isWide: position.isWide)
                if position.isWide {
                    DayPager(position: position, context: context) { WideMonthPage(first: $0) }
                } else {
                    DayPager(position: position, context: context) { CompactMonthPage(first: $0) }
                        // Seven columns have no room for larger numbers. Set out here, so that
                        // it holds for the measurements in the cells too.
                        .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
                        .frame(height: 6 * min(rowHeight, 60))
                    Divider()
                    SelectedDayEvents()
                }
            }
            .id(position.isWide)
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
            .font(.caption.weight(.medium))
            .foregroundStyle(.secondary)
            .dynamicTypeSize(...DynamicTypeSize.accessibility1)
            .padding(.vertical, Theme.Space.xs)
            .accessibilityHidden(true)
        }
    }

    // MARK: - The small grid

    private struct CompactMonthPage: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        let first: Day

        var body: some View {
            let context = model.clock.context
            let month = PhoneMonth(containing: first, in: context)
            let events = Dictionary(
                uniqueKeysWithValues: Agenda(of: model.occurrences, on: month.days, in: context)
                    .sections.map { ($0.day, $0.rows) })
            VStack(spacing: 0) {
                ForEach(month.weekStarts) { week in
                    HStack(spacing: 0) {
                        ForEach(week..<week + 7) { day in
                            CompactDayCell(
                                day: day, events: events[day] ?? [],
                                isInMonth: month.month.contains(day),
                                isToday: day == model.clock.today,
                                isSelected: day == phone.position.day)
                        }
                    }
                }
            }
        }
    }

    private struct CompactDayCell: View {
        private static let mostDots = 4

        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.colorScheme) private var colorScheme
        @Environment(\.colorSchemeContrast) private var contrast
        @ScaledMetric(relativeTo: .body) private var circle: CGFloat = 32

        let day: Day
        let events: [Agenda.Row]
        let isInMonth: Bool
        let isToday: Bool
        let isSelected: Bool

        var body: some View {
            let context = model.clock.context
            let number = context.format(day, context.style.day())
            Button {
                // A day at the edge belongs to the next page.
                isInMonth ? phone.select(day) : phone.go(to: day)
            } label: {
                VStack(spacing: Theme.Space.xxs) {
                    Text(number)
                        .font(Theme.Typeface.monthDay)
                        .fontWeight(isToday || isSelected ? .semibold : .regular)
                        .foregroundStyle(numberStyle)
                        .frame(width: circle, height: circle)
                        .background {
                            if isToday {
                                Circle().fill(.dazeAccent)
                            } else if isSelected {
                                Circle().fill(.primary.opacity(0.12))
                            }
                        }
                        .overlay {
                            if isToday, isSelected {
                                Circle().strokeBorder(.dazeAccentInk, lineWidth: 1.5).padding(-3)
                            }
                        }
                    HStack(spacing: 3) {
                        ForEach(events.prefix(Self.mostDots)) { row in
                            Circle()
                                .fill(
                                    EventPalette(hex: row.occurrence.color, colorScheme, contrast)
                                        .mark.color
                                )
                                .frame(width: 5, height: 5)
                        }
                    }
                    .frame(height: 6)
                    .opacity(isInMonth ? 1 : Theme.Month.outsideOpacity)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityShowsLargeContentViewer { Text(number) }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(PhoneDayWording.name(of: day, isToday: isToday, in: context))
            .accessibilityValue(PhoneDayWording.count(events.count))
            .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : .isButton)
            .accessibilityAction { phone.go(to: day) }
            .accessibilityAction(named: "New Event") { model.createEvent(on: day) }
        }

        private var numberStyle: AnyShapeStyle {
            if isToday { return AnyShapeStyle(.white) }
            return isInMonth ? AnyShapeStyle(.primary) : AnyShapeStyle(.tertiary)
        }
    }

    /// Days in VoiceOver's words.
    enum PhoneDayWording {
        static func name(of day: Day, isToday: Bool, in context: DateContext) -> Text {
            let date = context.format(
                day, context.style.weekday(.wide).month(.wide).day().year())
            return isToday ? Text("Today, \(date)") : Text(date)
        }

        static func count(_ events: Int) -> Text {
            Text(
                "^[\(events) event](inflect: true)",
                comment: "VoiceOver: how many events a day has.")
        }
    }

    private struct SelectedDayEvents: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        var body: some View {
            let day = phone.position.day
            let rows =
                Agenda(of: model.occurrences, on: day..<day + 1, in: model.clock.context)
                .sections.first?.rows ?? []
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    PhoneDayTitle(day: day)
                        .font(.headline)
                        .padding(.horizontal, Theme.Space.xl)
                        .padding(.top, Theme.Space.l)
                        .padding(.bottom, Theme.Space.xs)
                    PhoneDayRows(rows: rows)
                }
            }
            .gesture(SidewaysSwipe())
            // Another day starts from its top.
            .id(day)
        }
    }

    // MARK: - The wide grid

    private struct WideMonthPage: View {
        @Environment(AppModel.self) private var model
        @ScaledMetric(relativeTo: .caption) private var line = Theme.Month.line
        @State private var height: CGFloat = 0

        let first: Day

        var body: some View {
            let context = model.clock.context
            let grid = MonthGrid(containing: first, in: context)
            let items = model.occurrences.map { LayoutItem($0, in: context) }
            let occurrences = Dictionary(
                model.occurrences.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            let metrics = WeekRowMetrics(
                header: Theme.Month.headerHeight, line: line, spacing: Theme.Month.lineSpacing)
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
            // Day view and the agenda show the same events at any size.
            .dynamicTypeSize(...DynamicTypeSize.xLarge)
        }
    }

    private struct WideWeekRow: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        let week: WeekLayout
        let month: Range<Day>
        let metrics: WeekRowMetrics
        let lines: Int
        let occurrences: [String: OccurrenceView]

        var body: some View {
            let fitted = week.fitted(lines: lines)
            WeekRowLayout(metrics: metrics) {
                ForEach(week.days) { day in
                    WideDayCell(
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

    private struct WideDayCell: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        let day: Day
        let isInMonth: Bool
        let eventCount: Int
        let headerHeight: CGFloat

        var body: some View {
            let context = model.clock.context
            let isToday = day == model.clock.today
            Rectangle()
                .fill(.dayWash(day == phone.position.day ? .selected : context.isWeekend(day) ? .weekend : .plain))
                .overlay(alignment: .top) {
                    Rectangle().fill(.gridRow).frame(height: Theme.Space.hairline)
                }
                .overlay(alignment: .leading) {
                    Rectangle().fill(.gridColumn).frame(width: Theme.Space.hairline)
                }
                .overlay(alignment: .topLeading) {
                    Text(context.format(day, context.style.day()))
                        .font(.subheadline.monospacedDigit())
                        .fontWeight(isToday ? .semibold : .regular)
                        .foregroundStyle(
                            isToday
                                ? AnyShapeStyle(.white)
                                : isInMonth ? AnyShapeStyle(.primary) : AnyShapeStyle(.tertiary))
                        .frame(minWidth: Theme.Month.numberSize, minHeight: Theme.Month.numberSize)
                        .background { if isToday { Circle().fill(.dazeAccent) } }
                        .padding(.leading, Theme.Space.xs)
                        .frame(height: headerHeight)
                }
                .contentShape(.rect)
                .onTapGesture { phone.openDay(day) }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(PhoneDayWording.name(of: day, isToday: isToday, in: context))
                .accessibilityValue(PhoneDayWording.count(eventCount))
                .accessibilityAddTraits(.isButton)
                .accessibilityAction { phone.openDay(day) }
                .accessibilityAction(named: "New Event") { model.createEvent(on: day) }
        }
    }

    // MARK: - Shared with the all-day row

    /// An event as a bar or a line, in the wide month and above the time grid.
    struct PhoneEventChip: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        /// Only above the time grid, where a chip can be dragged.
        @Environment(GridDragSession.self) private var session: GridDragSession?

        let occurrence: OccurrenceView
        let segment: WeekLayout.Segment

        var body: some View {
            // A narrow column has no room for a time next to the title.
            EventChip(
                title: occurrence.displayTitle, hex: occurrence.color,
                treatment: occurrence.treatment, time: nil, isBar: segment.isBar,
                isSelected: false, continuesBefore: segment.continuesBefore,
                continuesAfter: segment.continuesAfter)
                .onTapGesture {
                    // The finger that let go of an event isn't tapping it.
                    if session?.drag == nil { phone.open(occurrence) }
                }
                .phoneEventAccessibility(occurrence)
        }
    }

    struct PhoneMoreButton: View {
        let count: Int
        let action: () -> Void

        var body: some View {
            Button(action: action) {
                Text("+\(count) more")
                    .font(Theme.Typeface.event)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                    .contentShape(.rect)
            }
            .buttonStyle(.plain)
        }
    }
#endif
