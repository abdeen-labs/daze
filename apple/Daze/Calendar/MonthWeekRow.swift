#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// One week of the month: seven day cells with the week's events laid over them.
    struct MonthWeekRow: View {
        @Environment(AppModel.self) private var model

        let week: WeekLayout
        let fitted: WeekLayout.Fitted
        let month: Range<Day>
        let metrics: WeekRowMetrics
        let showsTimes: Bool
        let occurrences: [String: OccurrenceView]

        var body: some View {
            let context = model.clock.context
            WeekRowLayout(metrics: metrics) {
                ForEach(0..<7) { column in
                    let day = week.start + column
                    MonthDayCell(
                        day: day, isInMonth: month.contains(day), isToday: day == model.clock.today,
                        isWeekend: context.isWeekend(day), isSelected: day == model.selectedDay,
                        eventCount: week.occurrenceIDs(on: day).count, headerHeight: metrics.header)
                        .weekSlot(.day(column))
                        .accessibilitySortPriority(priority(column: column, line: -1))
                }
                ForEach(fitted.segments) { segment in
                    if let occurrence = occurrences[segment.id] {
                        chip(occurrence, segment, context)
                            .weekSlot(
                                .line(
                                    segment.lane, columns: segment.columns,
                                    flushLeading: segment.continuesBefore,
                                    flushTrailing: segment.continuesAfter))
                            .accessibilitySortPriority(
                                priority(column: segment.columns.lowerBound, line: segment.lane))
                    }
                }
                ForEach(week.days) { day in
                    let column = week.start.distance(to: day)
                    let count = fitted.hiddenCounts[column]
                    if count > 0 {
                        moreButton(day: day, count: count, column: column)
                    }
                }
            }
            .clipped()
            .accessibilityElement(children: .contain)
            .onChange(of: model.openDetail) {
                model.openInListIfHidden(in: week, showing: fitted)
            }
        }

        private func chip(
            _ occurrence: OccurrenceView, _ segment: WeekLayout.Segment, _ context: DateContext
        ) -> some View {
            let anchor = DetailPresentation.Anchor.chip(week: week.start)
            let day = week.start + segment.columns.lowerBound
            let isSelected = occurrence.id == model.selectedOccurrenceID
            let showsTime = showsTimes && occurrence.allDay == nil && !segment.continuesBefore
            return EventChip(
                title: occurrence.displayTitle, hex: occurrence.color,
                treatment: occurrence.treatment,
                time: showsTime ? context.compactTime(ms: occurrence.startMs) : nil,
                isBar: segment.isBar, isSelected: isSelected,
                continuesBefore: segment.continuesBefore, continuesAfter: segment.continuesAfter)
                .opacity(isOutside(segment) ? Theme.Month.outsideOpacity : 1)
                .eventInteraction(
                    occurrence, on: day, anchor: anchor, isSelected: isSelected,
                    isDetailOpen: model.openDetail
                        == DetailPresentation(occurrenceID: occurrence.id, anchor: anchor))
        }

        /// Every day the event covers here belongs to a neighboring month.
        private func isOutside(_ segment: WeekLayout.Segment) -> Bool {
            !segment.columns.contains { month.contains(week.start + $0) }
        }

        private func moreButton(day: Day, count: Int, column: Int) -> some View {
            let ids = week.occurrenceIDs(on: day)
            let shown = Set(fitted.segments.map(\.id))
            let hidesSelection =
                model.selectedOccurrenceID.map { ids.contains($0) && !shown.contains($0) } ?? false
            // The day gives up its last line for this; see `WeekLayout.fitted`.
            let line = (fitted.segments.filter { $0.columns.contains(column) }.map(\.lane).max() ?? -1) + 1
            return MoreEventsButton(
                day: day, count: count, hidesSelection: hidesSelection,
                occurrences: ids.compactMap { occurrences[$0] })
                .weekSlot(
                    .line(line, columns: column...column, flushLeading: false, flushTrailing: false))
                .accessibilitySortPriority(priority(column: column, line: line))
        }

        /// Reads the week day by day, and each day from the top. Higher goes first.
        private func priority(column: Int, line: Int) -> Double {
            Double(1000 * (7 - column) - line)
        }
    }

    /// One day: its number, its background and the empty space that responds to clicks.
    private struct MonthDayCell: View {
        @Environment(AppModel.self) private var model
        @Environment(\.appearsActive) private var appearsActive

        let day: Day
        let isInMonth: Bool
        let isToday: Bool
        let isWeekend: Bool
        let isSelected: Bool
        let eventCount: Int
        let headerHeight: CGFloat

        var body: some View {
            background
                .overlay(alignment: .top) {
                    Rectangle().fill(.gridRow).frame(height: Theme.Space.hairline)
                }
                .overlay(alignment: .leading) {
                    Rectangle().fill(.gridColumn).frame(width: Theme.Space.hairline)
                }
                .contentShape(.rect)
                .onTapGesture { model.click(day: day, count: currentClickCount) }
                .contextMenu {
                    Button("New Event") { model.createEvent(on: day) }
                    Button("New All-Day Event") { model.createEvent(on: day, allDay: true) }
                }
                // The number alone stands for the day. If the whole cell did, it would cover
                // the day's events for anyone exploring the screen with VoiceOver.
                .accessibilityHidden(true)
                .overlay(alignment: .top) {
                    number
                        .allowsHitTesting(false)
                }
        }

        private var number: some View {
            Text(label)
                .font(Theme.Typeface.monthDay)
                .fontWeight(isToday ? .semibold : .regular)
                .foregroundStyle(numberStyle)
                .lineLimit(1)
                .padding(.horizontal, isToday && isFirstOfMonth ? Theme.Space.s : 0)
                .frame(
                    minWidth: isToday ? Theme.Month.numberSize : nil,
                    minHeight: Theme.Month.numberSize)
                .background {
                    if isToday { Capsule().fill(.dazeAccent) }
                }
                // The circle reaches out so that today's number stays in line with the rest.
                .padding(.leading, isToday ? Theme.Space.xs : Theme.Space.m)
                .frame(maxWidth: .infinity, alignment: .leading)
                .frame(height: headerHeight)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(accessibilityLabel)
                .accessibilityValue(
                    Text(
                        "^[\(eventCount) event](inflect: true)",
                        comment: "VoiceOver: how many events a day has."))
                .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : .isButton)
                .accessibilityAction { model.click(day: day, count: 1) }
                .accessibilityAction(named: "New Event") { model.createEvent(on: day) }
        }

        /// The first of a month names it, so the edges of the grid explain themselves.
        private var label: String {
            let style = model.clock.context.style
            return model.clock.context.format(
                day, isFirstOfMonth ? style.month(.abbreviated).day() : style.day())
        }

        private var isFirstOfMonth: Bool { day == day.firstOfMonth }

        private var numberStyle: AnyShapeStyle {
            if isToday { return AnyShapeStyle(.white) }
            if !isInMonth { return AnyShapeStyle(.tertiary) }
            return isWeekend ? AnyShapeStyle(.secondary) : AnyShapeStyle(.primary)
        }

        private var background: some View {
            let wash: DayWash.Kind =
                if isSelected {
                    appearsActive ? .selected : .selectedInactive
                } else {
                    isWeekend ? .weekend : .plain
                }
            return Rectangle().fill(.dayWash(wash))
        }

        private var accessibilityLabel: Text {
            let context = model.clock.context
            let date = context.format(
                day, context.style.weekday(.wide).month(.wide).day().year())
            return isToday ? Text("Today, \(date)") : Text(date)
        }
    }
#endif
