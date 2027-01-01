#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// macOS day and week view: day headers, all-day section, and scrollable 24-hour grid.
    struct TimeGridView: View {
        @Environment(AppModel.self) private var model
        @Environment(\.layoutDirection) private var layoutDirection
        @ScaledMetric(relativeTo: .subheadline) private var labelWidth = Theme.Grid.labelWidth
        @ScaledMetric(relativeTo: .subheadline) private var baseHourHeight = Theme.Grid
            .hourHeight
        @State private var session: GridDragSession
        @State private var position = ScrollPosition()
        /// Non-observable box updated during scroll to avoid triggering view invalidation.
        @State private var visible = VisibleRange()
        /// Effective hour height; expands beyond `baseHourHeight` to fill tall windows.
        @State private var hourHeight = Theme.Grid.hourHeight
        /// Quantized width of the day columns to avoid redundant grid relayout during live window
        /// resizing.
        @State private var gridWidth: CGFloat = 0
        /// Width reserved for a persistent classic scroll bar, if shown.
        @State private var scrollBarWidth: CGFloat = 0

        /// Snapshot of displayed days, preserved while this view transitions out to month view.
        private let days: Range<Day>
        private let isWeek: Bool

        /// Accepts an optional custom `GridDragSession` for previews and tests.
        init(
            days: Range<Day>, isWeek: Bool,
            session: @autoclosure @escaping () -> GridDragSession = GridDragSession()
        ) {
            self.days = days
            self.isWeek = isWeek
            _session = State(initialValue: session())
        }

        var body: some View {
            let context = model.clock.context
            let occurrences = Dictionary(
                model.occurrences.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            let bars = model.occurrences.map { LayoutItem($0, in: context) }.filter(\.isBar)
            let reminders = model.reminderEntries.filter { $0.minute == nil }
            let today = model.clock.today
            // Widen today's column only in multi-day week view.
            let wideDay = isWeek ? today : nil
            let dayCount = days.lowerBound.distance(to: days.upperBound)
            VStack(spacing: 0) {
                Pages(travel: model.travel) { offset in
                    let days = days(onPage: offset)
                    let columns = columns(of: days, wideDay: wideDay)
                    VStack(spacing: 0) {
                        DayHeaders(days: days, columns: columns, isWeek: isWeek)
                        AllDaySection(
                            row: WeekLayout(
                                start: days.lowerBound, dayCount: dayCount,
                                items: bars + reminders.map { LayoutItem($0, in: context) }),
                            columns: columns, occurrences: occurrences,
                            reminders: Dictionary(
                                reminders.map { ($0.id, $0) },
                                uniquingKeysWith: { first, _ in first }))
                    }
                }
                .padding(.leading, labelWidth)
                .padding(.trailing, scrollBarWidth)
                ScrollView {
                    HStack(alignment: .top, spacing: 0) {
                        HourLabels(hourHeight: hourHeight, showsNow: days.contains(today))
                            .frame(width: labelWidth)
                        Pages(travel: model.travel) { offset in
                            TimeGridDays(
                                geometry: TimeGridGeometry(
                                    days: days(onPage: offset), width: gridWidth,
                                    hourHeight: hourHeight, wideDay: wideDay))
                        }
                        .passesSidewaysWheel()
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
                    session.scrolled = max(0, rect.minY)
                }
                .onGeometryChange(for: CGFloat.self) { [baseHourHeight] proxy in
                    max(baseHourHeight, (proxy.size.height / 24).rounded(.up))
                } action: {
                    hourHeight = $0
                    session.geometry.hourHeight = $0
                }
                .fadesScrollEdges()
                .background {
                    Pages(travel: model.travel) { offset in
                        let days = days(onPage: offset)
                        DayLanes(days: days, columns: columns(of: days, wideDay: wideDay))
                    }
                    .padding(.leading, labelWidth)
                    .padding(.trailing, scrollBarWidth)
                    // Keep the outgoing page aligned with its columns if the all-day header height
                    // changes.
                    .geometryGroup()
                }
            }
            .swipesPages(of: model.travel, margin: labelWidth + scrollBarWidth) {
                !session.isActive && !model.isShowingEdit && model.reminders.form == nil
            } began: {
                model.closePopovers()
            } turn: {
                model.movePeriod(by: $0)
            }
            .pinchesToZoom { session.geometry.day(atX: $0.x - labelWidth) }
            .background { DragFeedback() }
            .motion(Theme.Motion.page, value: model.travel.page)
            .motion(Theme.Motion.page, value: isWeek)
            .motion(
                model.isShowingEdit || session.isActive ? nil : Theme.Motion.slide,
                value: model.reloads)
            .motion(
                session.isActive ? nil : Theme.Motion.slide, value: model.reminders.reloads)
            .coordinateSpace(.named("timeGridView"))
            .environment(session)
            .onAppear(perform: scrollToOpeningTime)
            .onChange(of: model.todayRequests) {
                Theme.Motion.run(Theme.Motion.page) { scrollToOpeningTime() }
            }
            .onChange(of: model.occurrences) { session.reloaded() }
            .onChange(of: model.reminderEntries) { session.reloaded() }
            .onChange(of: days, initial: true) {
                session.cancel()
                session.geometry.days = days
            }
            .onChange(of: wideDay, initial: true) { session.geometry.wideDay = wideDay }
            .onChange(of: model.openDetail) { _, detail in
                // Scroll to events opened externally (e.g., menu bar or search); leave clicked
                // visible blocks in place.
                if detail != nil { revealSelection(onlyIfHidden: true) }
            }
            .onChange(of: model.reminders.openDetail) { _, detail in
                if detail != nil { revealSelection(onlyIfHidden: true) }
            }
            .onChange(of: model.editorRequest?.id) { revealEdited() }
            .onChange(of: model.editorForm?.startDay) { revealEdited() }
            .calendarKeyboard(
                onEscape: { session.cancel() }, onMove: { revealSelection() },
                onArrow: { model.moveSelectionInTimeGrid($0) })
        }

        /// Returns the day range shifted by `offset` pages from `days`.
        private func days(onPage offset: Int) -> Range<Day> {
            let distance = offset * days.lowerBound.distance(to: days.upperBound)
            return days.lowerBound + distance..<days.upperBound + distance
        }

        private func columns(of days: Range<Day>, wideDay: Day?) -> DayColumns {
            TimeGridGeometry(days: days, width: 0, hourHeight: hourHeight, wideDay: wideDay).columns
        }

        private func updateGeometry(width: CGFloat) {
            session.geometry.width = width
            gridWidth = (width / 20).rounded(.down) * 20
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

        /// Scrolls to reveal the selected timed event; skips scrolling if `onlyIfHidden` and
        /// already partially visible.
        private func revealSelection(onlyIfHidden: Bool = false) {
            let context = model.clock.context
            if let entry = model.selectedReminder {
                guard let minute = entry.minute, model.visibleDays.contains(entry.day) else { return }
                let start = WallSpan.minutes(at: entry.day, minute: minute)
                let piece = WallSpan(start: start, end: start + TimeDrag.step)
                    .pieces(of: entry.id, in: model.visibleDays).first
                if let piece { reveal(piece, onlyIfHidden: onlyIfHidden) }
                return
            }
            guard let occurrence = model.selectedOccurrence,
                !LayoutItem(occurrence, in: context).isBar,
                let piece = occurrence.wallSpan(in: context)
                    .pieces(of: occurrence.id, in: model.visibleDays).first
            else { return }
            reveal(piece, onlyIfHidden: onlyIfHidden)
        }

        /// Scrolls the edited event into view so the side-anchored editor card has an on-screen anchor.
        private func revealEdited() {
            let piece = model.editorForm?.gridSpan(in: model.clock.context)?
                .pieces(of: "edited", in: model.visibleDays).first
            if let piece { reveal(piece, onlyIfHidden: false) }
        }

        private func reveal(_ piece: WallSpan.Piece, onlyIfHidden: Bool) {
            let frame = session.geometry.frame(of: .init(alone: piece))
            if onlyIfHidden, visible.range.overlaps(frame.minY..<frame.maxY) { return }
            if let y = TimeGridGeometry.offset(
                showing: frame.minY..<frame.maxY, in: visible.range)
            {
                Theme.Motion.run(Theme.Motion.page) { position.scrollTo(y: y) }
            }
        }
    }

    /// Triggers trackpad alignment haptics on each drag snap step. Isolated in its own view so
    /// `session.drag` changes do not invalidate the grid.
    private struct DragFeedback: View {
        @Environment(GridDragSession.self) private var session

        var body: some View {
            Color.clear
                .sensoryFeedback(trigger: session.drag) { old, new in
                    old != nil && new != nil ? .alignment : nil
                }
        }
    }

    private final class VisibleRange {
        var range: Range<CGFloat> = 0..<0
    }

    // MARK: Headers

    /// Day header row; single-click selects a day, double-click switches to day view.
    private struct DayHeaders: View {
        @Environment(AppModel.self) private var model
        @ScaledMetric(relativeTo: .title3) private var height = Theme.Grid.headerHeight

        let days: Range<Day>
        let columns: DayColumns
        let isWeek: Bool

        var body: some View {
            WeekRowLayout(
                start: days.lowerBound, metrics: WeekRowMetrics(header: 0, line: height), columns: columns
            ) {
                ForEach(days) { day in
                    DayHeader(
                        day: day, isToday: day == model.clock.today,
                        isSelected: day == model.selectedDay && isWeek)
                        .weekSlot(.day(day))
                }
            }
            .frame(height: height)
            .accessibilityElement(children: .contain)
        }
    }

    private struct DayHeader: View {
        @Environment(AppModel.self) private var model
        @State private var isHovered = false

        let day: Day
        let isToday: Bool
        let isSelected: Bool

        var body: some View {
            let context = model.clock.context
            let number = Text(context.format(day, context.style.day()))
                .font(Theme.Typeface.gridDay)
                .foregroundStyle(isToday ? .dazeAccent : .dazeInk)
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .firstTextBaseline, spacing: Theme.Space.s) {
                    number
                    Group {
                        if isToday {
                            Text("Today").fontWeight(.bold)
                        } else {
                            weekday(.abbreviated)
                        }
                    }
                    .font(Theme.Typeface.weekday)
                }
                HStack(alignment: .firstTextBaseline, spacing: Theme.Space.xs) {
                    number
                    weekday(.narrow).font(Theme.Typeface.weekday)
                }
                number
            }
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, 10)
            .lineLimit(1)
            .frame(maxHeight: .infinity)
            .background {
                Pill().fill(.dazeLane).padding(.vertical, 5)
                    .opacity(isSelected ? 1 : isHovered ? 0.6 : 0)
                    .animation(Theme.Motion.hover, value: isSelected)
                    .animation(Theme.Motion.hover, value: isHovered)
            }
            .padding(.leading, Theme.Grid.gap / 2)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
            .clipped()
            .contentShape(.rect)
            .onHover { isHovered = $0 && model.viewMode == .week }
            .onTapGesture { model.clickNumber(of: day, count: currentClickCount) }
            .contextMenu { DayMenuItems(day: day) }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(label)
            .accessibilityAddTraits(isSelected ? [.isHeader, .isButton, .isSelected] : [.isHeader, .isButton])
            .accessibilityAction { model.click(day: day, count: 1) }
            .accessibilityAction(named: "Open day") { model.openDay(day) }
            .accessibilityAction(named: "New event") { model.createEvent(on: day) }
        }

        private func weekday(_ width: Date.FormatStyle.Symbol.Weekday) -> some View {
            let context = model.clock.context
            return Text(context.format(day, context.style.weekday(width)))
                .foregroundStyle(.dazeMuted)
        }

        private var label: Text {
            let context = model.clock.context
            let date = context.format(day, context.style.weekday(.wide).month(.wide).day().year())
            return isToday ? Text("Today, \(date)") : Text(date)
        }
    }

    // MARK: Grid

    private struct TimeGridDays: View {
        @Environment(AppModel.self) private var model

        /// Geometry carrying quantized width used only to compute side-by-side column capacity.
        let geometry: TimeGridGeometry

        var body: some View {
            let (days, hourHeight) = (geometry.days, geometry.hourHeight)
            let contents = GridContents(
                model.occurrences, model.reminderEntries, in: geometry,
                context: model.clock.context, keeping: model.keptInGrid)
            TimeGridLayout(days: days, hourHeight: hourHeight, wideDay: geometry.wideDay) {
                ForEach(days) { day in
                    TimeGridColumn(day: day, hasLines: days.count == 1)
                        .timeGridSlot(.column(day))
                }
                if days.contains(model.clock.today) {
                    NowLine(hourHeight: hourHeight)
                        .timeGridSlot(.column(model.clock.today))
                }
                TimeGridBlocks(blocks: contents.blocks, days: days, hourHeight: hourHeight)
                ReminderGridChips(placed: contents.reminders, days: days)
                MoreBlocks(more: contents.more, geometry: geometry)
                ReminderDragPreview(days: days, hourHeight: hourHeight)
                TimeDragPreview(days: days, hourHeight: hourHeight)
                EditedEventPreview(days: days, hourHeight: hourHeight)
            }
            // Animate grid reflow when selecting an item promotes it out of a "+N more" block.
            .motion(Theme.Motion.slide, value: contents.more.map { $0.occurrences.map(\.id) })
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
                    isDragged: id == session.occurrence?.id || id == model.editedOccurrenceID,
                    isDetailOpen: model.openDetail
                        == DetailPresentation(occurrenceID: id, anchor: .block(day: piece.day)))
                    .transition(.grow)
                    .timeGridSlot(.block(block.placed))
                    .accessibilitySortPriority(geometry.priority(of: piece))
            }
        }
    }

    /// Interactive day-column background supporting drag-to-create and double-click event creation.
    /// Visual lane chrome is rendered separately by `DayLanes`.
    private struct TimeGridColumn: View {
        @Environment(AppModel.self) private var model
        @Environment(GridDragSession.self) private var session

        let day: Day
        let hasLines: Bool

        var body: some View {
            Color.clear
                .overlay { if hasLines { HourLines() } }
                .padding(.horizontal, Theme.Grid.gap / 2)
                .contentShape(.rect)
                .onTapGesture(coordinateSpace: .timeGrid) { location in
                    model.click(session.geometry.point(at: location), count: currentClickCount)
                }
                .dragsTime(.create)
                .contextMenu { DayMenuItems(day: day) }
                // Day accessibility is handled by `DayHeader`.
                .accessibilityHidden(true)
        }
    }

    private struct TimeGridBlock: View {
        @Environment(AppModel.self) private var model

        let block: GridBlock
        let height: CGFloat
        let isSelected: Bool
        let isDragged: Bool
        let isDetailOpen: Bool

        var body: some View {
            let occurrence = block.occurrence
            let piece = block.placed.piece
            TimelineView(.everyMinute) { timeline in
                EventBlock(
                    title: occurrence.displayTitle, hex: occurrence.color,
                    treatment: occurrence.treatment, time: block.time,
                    location: occurrence.location, isSelected: isSelected && !isDragged,
                    isPast: occurrence.isPast(nowMs: model.clock.now(timeline.date).ms),
                    height: height, continuesBefore: piece.continuesBefore,
                    continuesAfter: piece.continuesAfter)
            }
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

        /// Top/bottom resize handle; capped at a quarter of block height so short blocks remain draggable.
        private func edge(_ position: FrameResizePosition) -> some View {
            Color.clear
                .contentShape(.rect)
                .frame(height: min(6, height / 4))
                .pointerStyle(.frameResize(position: position))
        }
    }

    #if DEBUG
        #Preview("Week") {
            CalendarContentView()
                .sampleModel()
                .padding()
                .frame(width: 900, height: 640)
        }
    #endif
#endif
