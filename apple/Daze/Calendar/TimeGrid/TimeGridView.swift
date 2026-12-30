#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// The week and day views: day names, the all-day section, and 24 hours that scroll.
    struct TimeGridView: View {
        @Environment(AppModel.self) private var model
        @Environment(\.layoutDirection) private var layoutDirection
        @ScaledMetric(relativeTo: .subheadline) private var labelWidth = Theme.Grid.labelWidth
        @ScaledMetric(relativeTo: .subheadline) private var baseHourHeight = Theme.Grid
            .hourHeight
        @State private var session: GridDragSession
        @State private var position = ScrollPosition()
        /// Written while scrolling, so it must not be something views observe.
        @State private var visible = VisibleRange()
        /// Larger than the base only where a tall window has room for more than 24 hours.
        @State private var hourHeight = Theme.Grid.hourHeight
        /// The room a scroll bar that is always visible takes from the grid.
        @State private var scrollBarWidth: CGFloat = 0

        /// Previews and tests pass their own session to show a drag without a pointer.
        init(session: @autoclosure @escaping () -> GridDragSession = GridDragSession()) {
            _session = State(initialValue: session())
        }

        var body: some View {
            let context = model.clock.context
            let days = model.visibleDays
            let occurrences = Dictionary(
                model.occurrences.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            let bars = model.occurrences.map { LayoutItem($0, in: context) }.filter(\.isBar)
            VStack(spacing: 0) {
                Group {
                    DayHeaders(days: days)
                        .padding(.leading, labelWidth)
                    HStack(alignment: .top, spacing: 0) {
                        Text("all-day", comment: "Beside the row of events that last all day.")
                            .font(Theme.Typeface.hour)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            // Beside the first line of events.
                            .frame(height: Theme.Month.line)
                            .padding(.top, Theme.Space.xs)
                            .padding(.trailing, Theme.Space.m)
                            .frame(width: labelWidth, alignment: .trailing)
                            .accessibilityHidden(true)
                        AllDaySection(
                            row: WeekLayout(
                                start: days.lowerBound,
                                dayCount: days.lowerBound.distance(to: days.upperBound),
                                items: bars),
                            occurrences: occurrences)
                    }
                }
                .padding(.trailing, scrollBarWidth)
                Rectangle().fill(.gridEdge).frame(height: Theme.Space.hairline)
                ScrollView {
                    HStack(alignment: .top, spacing: 0) {
                        HourLabels(hourHeight: hourHeight)
                            .frame(width: labelWidth)
                        TimeGridDays(days: days, hourHeight: hourHeight)
                            .onGeometryChange(for: CGFloat.self, of: \.size.width) { width in
                                updateGeometry(width: width)
                            }
                    }
                    .onGeometryChange(for: CGFloat.self) { proxy in
                        (proxy.bounds(of: .named("timeGridView"))?.width ?? proxy.size.width)
                            - proxy.size.width
                    } action: {
                        scrollBarWidth = max(0, $0)
                    }
                }
                .scrollPosition($position)
                .onScrollGeometryChange(for: CGRect.self, of: \.visibleRect) { _, rect in
                    visible.range = rect.minY..<max(rect.minY, rect.maxY)
                }
                .onGeometryChange(for: CGFloat.self) { [baseHourHeight] proxy in
                    max(baseHourHeight, (proxy.size.height / 24).rounded(.up))
                } action: {
                    hourHeight = $0
                    session.geometry.hourHeight = $0
                }
            }
            .coordinateSpace(.named("timeGridView"))
            .environment(session)
            .onAppear(perform: scrollToOpeningTime)
            .onChange(of: model.todayRequests, scrollToOpeningTime)
            .onChange(of: model.occurrences) { session.reloaded() }
            .onChange(of: days, initial: true) {
                session.cancel()
                session.geometry.days = days
            }
            .onChange(of: model.openDetail) { _, detail in
                // Something outside the grid, such as the menu bar, can open an event that is
                // scrolled away. A block that was clicked stays where it is.
                if detail != nil { revealSelection(onlyIfHidden: true) }
            }
            .calendarKeyboard(
                onEscape: { session.cancel() }, onMove: { revealSelection() },
                onArrow: { model.moveSelectionInTimeGrid($0) })
        }

        private func updateGeometry(width: CGFloat) {
            session.geometry.width = width
            session.geometry.isRightToLeft = layoutDirection == .rightToLeft
        }

        private func scrollToOpeningTime() {
            let clock = model.clock
            let minute = clock.context.wallMinutes(at: clock.now())
            let now =
                model.visibleDays.contains(clock.today)
                ? minute - WallSpan.minutes(at: clock.today, minute: 0) : nil
            position.scrollTo(
                y: CGFloat(TimeGridGeometry.openingMinute(now: now)) / 60 * hourHeight)
        }

        /// Scrolls just enough to show the selected event. `onlyIfHidden` leaves one that is
        /// partly in view alone.
        private func revealSelection(onlyIfHidden: Bool = false) {
            let context = model.clock.context
            guard let occurrence = model.selectedOccurrence,
                !LayoutItem(occurrence, in: context).isBar,
                let piece = occurrence.wallSpan(in: context)
                    .pieces(of: occurrence.id, in: model.visibleDays).first
            else { return }
            let frame = session.geometry.frame(of: .init(alone: piece))
            if onlyIfHidden, visible.range.overlaps(frame.minY..<frame.maxY) { return }
            if let y = TimeGridGeometry.offset(
                showing: frame.minY..<frame.maxY, in: visible.range)
            {
                position.scrollTo(y: y)
            }
        }
    }

    private final class VisibleRange {
        var range: Range<CGFloat> = 0..<0
    }

    // MARK: Around the grid

    /// The names of the days. A click selects a day and a double-click opens it.
    private struct DayHeaders: View {
        @Environment(AppModel.self) private var model

        let days: Range<Day>

        var body: some View {
            HStack(spacing: 0) {
                ForEach(days) { day in
                    DayHeader(
                        day: day, isToday: day == model.clock.today,
                        isSelected: day == model.selectedDay && model.viewMode == .week)
                }
            }
            .frame(height: Theme.Grid.headerHeight)
            .accessibilityElement(children: .contain)
        }
    }

    private struct DayHeader: View {
        @Environment(AppModel.self) private var model

        let day: Day
        let isToday: Bool
        let isSelected: Bool

        var body: some View {
            let context = model.clock.context
            HStack(alignment: .firstTextBaseline, spacing: Theme.Space.xs) {
                Text(context.format(day, context.style.weekday(.abbreviated)))
                    .font(Theme.Typeface.weekday)
                    .foregroundStyle(.secondary)
                Text(context.format(day, context.style.day()))
                    .font(Theme.Typeface.gridDay)
                    .foregroundStyle(isToday ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
                    .frame(
                        minWidth: isToday ? Theme.Grid.numberSize : nil,
                        minHeight: Theme.Grid.numberSize)
                    .background {
                        if isToday { Circle().fill(.dazeAccent) }
                    }
            }
            .padding(.leading, Theme.Space.m)
            .lineLimit(1)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
            .background {
                if isSelected {
                    RoundedRectangle(cornerRadius: Theme.Radius.block)
                        .fill(.dayWash(.selected))
                        .padding(Theme.Space.xxs)
                }
            }
            .contentShape(.rect)
            .onTapGesture {
                model.click(day: day, count: 1)
                if currentClickCount > 1 { model.setViewMode(.day) }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(label)
            .accessibilityAddTraits(isSelected ? [.isHeader, .isButton, .isSelected] : [.isHeader, .isButton])
            .accessibilityAction { model.click(day: day, count: 1) }
            .accessibilityAction(named: "New Event") { model.createEvent(on: day) }
        }

        private var label: Text {
            let context = model.clock.context
            let date = context.format(day, context.style.weekday(.wide).month(.wide).day().year())
            return isToday ? Text("Today, \(date)") : Text(date)
        }
    }

    /// The shading of one day, and the line in front of it. Shared with the all-day section.
    struct GridDayBackground: View {
        @Environment(AppModel.self) private var model

        let day: Day
        let isFirst: Bool

        var body: some View {
            let isWeek = model.viewMode == .week
            let wash: DayWash.Kind =
                if isWeek && day == model.clock.today {
                    .today
                } else if isWeek && model.clock.context.isWeekend(day) {
                    .weekend
                } else {
                    .plain
                }
            Rectangle().fill(.dayWash(wash))
                .overlay(alignment: .leading) {
                    Rectangle().fill(.gridColumn).frame(width: Theme.Space.hairline)
                }
        }
    }

    // MARK: The grid

    private struct TimeGridDays: View {
        @Environment(AppModel.self) private var model

        let days: Range<Day>
        let hourHeight: CGFloat

        var body: some View {
            TimeGridLayout(days: days, hourHeight: hourHeight) {
                ForEach(days) { day in
                    TimeGridColumn(day: day, isFirst: day == days.lowerBound)
                        .timeGridSlot(.column(days.lowerBound.distance(to: day)))
                }
                TimeGridBlocks(
                    blocks: GridBlock.blocks(
                        of: model.occurrences, on: days, hourHeight: hourHeight,
                        in: model.clock.context),
                    days: days, hourHeight: hourHeight)
                if days.contains(model.clock.today) {
                    NowLine(hourHeight: hourHeight)
                        .timeGridSlot(.column(days.lowerBound.distance(to: model.clock.today)))
                }
                TimeDragPreview(days: days, hourHeight: hourHeight)
            }
            .background {
                HourLines(hourHeight: hourHeight).fill(.gridRow)
            }
            .coordinateSpace(.timeGrid)
            .accessibilityElement(children: .contain)
        }
    }

    private struct TimeGridBlocks: View {
        @Environment(AppModel.self) private var model
        @Environment(GridDragSession.self) private var session

        let blocks: [GridBlock]
        let days: Range<Day>
        let hourHeight: CGFloat

        var body: some View {
            let geometry = TimeGridGeometry(days: days, width: 0, hourHeight: hourHeight)
            ForEach(blocks) { block in
                let id = block.occurrence.id
                let piece = block.placed.piece
                TimeGridBlock(
                    block: block, height: geometry.blockHeight(of: piece),
                    isSelected: id == model.selectedOccurrenceID,
                    isDragged: id == session.occurrence?.id,
                    isDetailOpen: model.openDetail
                        == DetailPresentation(occurrenceID: id, anchor: .block(day: piece.day)))
                    .timeGridSlot(.block(block.placed))
                    .accessibilitySortPriority(priority(piece))
            }
        }

        /// Reads day by day, and each day from the top. Higher goes first.
        private func priority(_ piece: WallSpan.Piece) -> Double {
            Double(piece.day.distance(to: days.upperBound) * 10_000 - piece.start)
        }
    }

    /// The empty space of one day: a drag draws a new event and a double-click makes one of
    /// the default length.
    private struct TimeGridColumn: View {
        @Environment(AppModel.self) private var model
        @Environment(GridDragSession.self) private var session

        let day: Day
        let isFirst: Bool

        var body: some View {
            GridDayBackground(day: day, isFirst: isFirst)
                .contentShape(.rect)
                .onTapGesture(coordinateSpace: .timeGrid) { location in
                    model.click(session.geometry.point(at: location), count: currentClickCount)
                }
                .dragsTime(.create)
                .contextMenu {
                    Button("New Event") { model.createEvent(on: day) }
                    Button("New All-Day Event") { model.createEvent(on: day, allDay: true) }
                }
                // The day's header stands for it.
                .accessibilityHidden(true)
        }
    }

    private struct TimeGridBlock: View {
        let block: GridBlock
        let height: CGFloat
        let isSelected: Bool
        let isDragged: Bool
        let isDetailOpen: Bool

        var body: some View {
            let occurrence = block.occurrence
            let piece = block.placed.piece
            EventBlock(
                title: occurrence.displayTitle, hex: occurrence.color,
                treatment: occurrence.treatment, time: block.time, location: occurrence.location,
                isSelected: isSelected && !isDragged, height: height,
                continuesBefore: piece.continuesBefore, continuesAfter: piece.continuesAfter)
                .opacity(isDragged ? Theme.Event.draggedOpacity : 1)
                .dragsTime(.move(block.span), of: occurrence, isEnabled: occurrence.canEdit)
                .overlay(alignment: .top) {
                    if occurrence.canEdit, !piece.continuesBefore {
                        edge(.top).dragsTime(.resizeStart(block.span), of: occurrence)
                    }
                }
                .overlay(alignment: .bottom) {
                    if occurrence.canEdit, !piece.continuesAfter {
                        edge(.bottom).dragsTime(.resizeEnd(block.span), of: occurrence)
                    }
                }
                .eventInteraction(
                    occurrence, on: piece.day, anchor: .block(day: piece.day),
                    isSelected: isSelected, isDetailOpen: isDetailOpen)
        }

        /// The strip that resizes. Short blocks keep half their height for moving.
        private func edge(_ position: FrameResizePosition) -> some View {
            Color.clear
                .contentShape(.rect)
                .frame(height: min(6, height / 4))
                .pointerStyle(.frameResize(position: position))
        }
    }

    #if DEBUG
        #Preview("Week") {
            TimeGridView()
                .sampleModel()
                .frame(width: 900, height: 640)
        }
    #endif
#endif
