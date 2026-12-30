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
        /// Width reserved for a persistent classic scroll bar, if shown.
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
            let reminders = model.reminderEntries.filter { $0.minute == nil }
            let today = model.clock.today
            // Widen today's column only in multi-day week view.
            let wideDay = model.viewMode == .week ? today : nil
            let columns = TimeGridGeometry(
                days: days, width: 0, hourHeight: hourHeight, wideDay: wideDay
            ).columns
            VStack(spacing: 0) {
                Group {
                    DayHeaders(days: days, columns: columns)
                    AllDaySection(
                        row: WeekLayout(
                            start: days.lowerBound,
                            dayCount: days.lowerBound.distance(to: days.upperBound),
                            items: bars + reminders.map { LayoutItem($0, in: context) }),
                        columns: columns, occurrences: occurrences,
                        reminders: Dictionary(
                            reminders.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first }))
                }
                .padding(.leading, labelWidth)
                .padding(.trailing, scrollBarWidth)
                ScrollView {
                    HStack(alignment: .top, spacing: 0) {
                        HourLabels(hourHeight: hourHeight, showsNow: days.contains(today))
                            .frame(width: labelWidth)
                        TimeGridDays(days: days, hourHeight: hourHeight, wideDay: wideDay)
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
                // Mask top corners of day columns during vertical scrolling.
                .mask {
                    LaneTops(columns: columns, leading: labelWidth, trailing: scrollBarWidth)
                        .flipsForRightToLeftLayoutDirection(true)
                }
            }
            .coordinateSpace(.named("timeGridView"))
            .environment(session)
            .onAppear(perform: scrollToOpeningTime)
            .onChange(of: model.todayRequests, scrollToOpeningTime)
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
                position.scrollTo(y: y)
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

        var body: some View {
            WeekRowLayout(
                metrics: WeekRowMetrics(header: 0, line: height), columns: columns
            ) {
                ForEach(days) { day in
                    DayHeader(
                        day: day, isToday: day == model.clock.today,
                        isSelected: day == model.selectedDay && model.viewMode == .week)
                        .weekSlot(.day(days.lowerBound.distance(to: day)))
                }
            }
            .frame(height: height)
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
                if isSelected { Pill().fill(.dazeLane).padding(.vertical, 5) }
            }
            .padding(.leading, Theme.Grid.gap / 2)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
            .clipped()
            .contentShape(.rect)
            .onTapGesture {
                model.click(day: day, count: 1)
                if currentClickCount > 1 { model.setViewMode(.day) }
            }
            .contextMenu {
                Button("New event") { model.createEvent(on: day) }
                Button("New all-day event") { model.createEvent(on: day, allDay: true) }
                    NewReminderItem(day: day)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(label)
            .accessibilityAddTraits(isSelected ? [.isHeader, .isButton, .isSelected] : [.isHeader, .isButton])
            .accessibilityAction { model.click(day: day, count: 1) }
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

        let days: Range<Day>
        let hourHeight: CGFloat
        let wideDay: Day?

        var body: some View {
            let blocks = GridBlock.blocks(
                of: model.occurrences, on: days, hourHeight: hourHeight, in: model.clock.context)
            TimeGridLayout(days: days, hourHeight: hourHeight, wideDay: wideDay) {
                ForEach(days) { day in
                    TimeGridColumn(day: day, isToday: day == model.clock.today)
                        .timeGridSlot(.column(days.lowerBound.distance(to: day)))
                }
                if days.contains(model.clock.today) {
                    NowLine(hourHeight: hourHeight)
                        .timeGridSlot(.column(days.lowerBound.distance(to: model.clock.today)))
                }
                TimeGridBlocks(blocks: blocks, days: days, hourHeight: hourHeight)
                ReminderGridChips(
                    placed: ReminderStacks.place(
                        model.reminderEntries, over: blocks.map(\.placed),
                        in: TimeGridGeometry(days: days, width: 0, hourHeight: hourHeight)),
                    days: days)
                ReminderDragPreview(days: days, hourHeight: hourHeight)
                TimeDragPreview(days: days, hourHeight: hourHeight)
                EditedEventPreview(days: days, hourHeight: hourHeight)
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
                    isDragged: id == session.occurrence?.id || id == model.editedOccurrenceID,
                    isDetailOpen: model.openDetail
                        == DetailPresentation(occurrenceID: id, anchor: .block(day: piece.day)))
                    .timeGridSlot(.block(block.placed))
                    .accessibilitySortPriority(priority(piece))
            }
        }

        /// VoiceOver sort priority: left-to-right by day, then top-to-bottom by start minute.
        private func priority(_ piece: WallSpan.Piece) -> Double {
            Double(piece.day.distance(to: days.upperBound) * 10_000 - piece.start)
        }
    }

    /// Background column for a day supporting drag-to-create and double-click event creation.
    private struct TimeGridColumn: View {
        @Environment(AppModel.self) private var model
        @Environment(GridDragSession.self) private var session

        let day: Day
        let isToday: Bool

        var body: some View {
            Rectangle()
                .fill(isToday ? .dazeToday : .dazeLane)
                .padding(.horizontal, Theme.Grid.gap / 2)
                .contentShape(.rect)
                .onTapGesture(coordinateSpace: .timeGrid) { location in
                    model.click(session.geometry.point(at: location), count: currentClickCount)
                }
                .dragsTime(.create)
                .contextMenu {
                    Button("New event") { model.createEvent(on: day) }
                    Button("New all-day event") { model.createEvent(on: day, allDay: true) }
                    NewReminderItem(day: day)
                }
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
            TimeGridView()
                .sampleModel()
                .padding()
                .frame(width: 900, height: 640)
        }
    #endif
#endif
