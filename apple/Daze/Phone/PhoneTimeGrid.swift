#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// iOS paged time-grid container supporting single-day, 3-day, and 7-day views.
    struct PhoneTimeGrid: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @ScaledMetric(relativeTo: .caption) private var scaledHour = Theme.Grid.hourHeight

        /// Passed in so the view keeps its days while it leaves for another view.
        let position: PhonePosition
        let state: PhoneGridState

        /// Clamps scaled hour height to match the grid's Dynamic Type ceiling.
        private var hourHeight: CGFloat { min(scaledHour, Theme.Grid.hourHeight * 1.4) }

        var body: some View {
            let count = position.columnCount ?? 1
            DayPager(position: position, context: model.clock.context) { first in
                let days = first..<first + count
                PhoneGridPage(
                    // Single-day mode appends a narrow peek column for the following day.
                    days: count == 1 ? first..<first + 2 : days, hasPeek: count == 1,
                    hourHeight: hourHeight, openingOffset: openingOffset(for: days),
                    offset: state.offset)
            }
            // Reset pager when switching column count (e.g., 1-day vs 3-day vs 7-day).
            .id(count)
            .environment(state)
            // Handled here because the page to reveal may not exist yet.
            .onChange(of: phone.revealRequests) { state.reveal() }
            .dynamicTypeSize(...DynamicTypeSize.xLarge)
            .task(id: model.settingsRevision) {
                let settings = try? await model.engine.run { try $0.appSettings() }
                if let settings { state.newEventMinutes = Int(settings.defaultEventMinutes) }
            }
        }

        private func openingOffset(for days: Range<Day>) -> CGFloat {
            let clock = model.clock
            let minute = clock.context.wallMinutes(at: clock.now())
            let now =
                days.contains(clock.today)
                ? minute - WallSpan.minutes(at: clock.today, minute: 0) : nil
            return CGFloat(TimeGridGeometry.openingMinute(now: now)) / 60 * hourHeight
        }
    }

    /// Shared state across time grid pages.
    @Observable
    final class PhoneGridState {
        /// Settled vertical scroll offset shared across pages; nil before the user scrolls.
        var offset: CGFloat?
        var newEventMinutes = 60
        var showsAllAllDay = false
        /// Incremented when pages should scroll back to their opening time.
        private(set) var reveals = 0

        func reveal() {
            offset = nil
            reveals += 1
        }
    }

    private struct PhoneGridPage: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(PhoneGridState.self) private var state
        @Environment(\.layoutDirection) private var layoutDirection
        @ScaledMetric(relativeTo: .caption) private var labelWidth = Theme.Grid.labelWidth
        @State private var session = GridDragSession()
        @State private var position: ScrollPosition
        @State private var edges = GridEdges()

        let days: Range<Day>
        /// True when the final column is a non-primary next-day peek; see `DayColumns.peek`.
        let hasPeek: Bool
        let hourHeight: CGFloat
        /// Initial vertical scroll offset before the user scrolls.
        let openingOffset: CGFloat

        init(
            days: Range<Day>, hasPeek: Bool, hourHeight: CGFloat, openingOffset: CGFloat,
            offset: CGFloat?
        ) {
            self.days = days
            self.hasPeek = hasPeek
            self.hourHeight = hourHeight
            self.openingOffset = openingOffset
            position = ScrollPosition(y: offset ?? openingOffset)
        }

        var body: some View {
            let peek = hasPeek ? Theme.Phone.peek : nil
            let peekDay = hasPeek ? days.upperBound - 1 : nil
            let columns = DayColumns(
                count: days.lowerBound.distance(to: days.upperBound), peek: peek)
            VStack(spacing: 0) {
                VStack(spacing: Theme.Space.xxs) {
                    PhoneAllDayRow(days: days, columns: columns, peekDay: peekDay)
                    PhoneGridHeader(days: days, columns: columns, peekDay: peekDay)
                }
                // Shared coordinate space so all-day drag gestures span both the bars and day headers.
                .coordinateSpace(.allDaySection)
                .onGeometryChange(for: CGFloat.self, of: \.size.height) {
                    session.allDayHeight = $0
                }
                .padding(.leading, labelWidth)
                ScrollView {
                    HStack(alignment: .top, spacing: 0) {
                        HourLabels(
                            hourHeight: hourHeight, showsNow: days.contains(model.clock.today)
                                && model.clock.today != peekDay
                        )
                        .frame(width: labelWidth)
                        PhoneGridDays(
                            days: days, peekDay: peekDay, hourHeight: hourHeight, edges: edges
                        ) { y in
                            position.scrollTo(y: y)
                            // Sync edge-scrolled offset to adjacent pages.
                            state.offset = y
                        }
                        .onGeometryChange(for: CGFloat.self, of: \.size.width) {
                            session.geometry.width = $0
                        }
                    }
                }
                .scrollPosition($position)
                .onScrollGeometryChange(for: ClosedRange<CGFloat>.self) { geometry in
                    let top = geometry.contentOffset.y
                    // Exclude bottom safe-area/dock inset from visible scroll height.
                    let height = geometry.containerSize.height - geometry.contentInsets.bottom
                    return top...top + max(0, height)
                } action: { _, visible in
                    edges.scroll.visible = visible.lowerBound..<visible.upperBound
                    session.scrolled = max(0, visible.lowerBound)
                }
                .onScrollPhaseChange { _, phase, context in
                    if phase == .idle, isCurrent { state.offset = context.geometry.contentOffset.y }
                }
                .scrollIndicators(.hidden)
                // Mask top corners of day columns during vertical scrolling.
                .mask {
                    LaneTops(columns: columns, leading: labelWidth)
                        .flipsForRightToLeftLayoutDirection(true)
                        .ignoresSafeArea()
                }
            }
            .motion(
                model.isShowingEdit || session.isActive ? nil : Theme.Motion.slide,
                value: model.reloads)
            .motion(
                session.isActive ? nil : Theme.Motion.slide, value: model.reminders.reloads)
            .environment(session)
            .onAppear {
                session.geometry = TimeGridGeometry(
                    days: days, width: session.geometry.width, hourHeight: hourHeight,
                    isRightToLeft: layoutDirection == .rightToLeft,
                    peek: hasPeek ? Theme.Phone.peek : nil)
            }
            .onChange(of: hourHeight) { session.geometry.hourHeight = hourHeight }
            .onChange(of: state.offset) { if !isCurrent { position.scrollTo(y: state.offset ?? openingOffset) } }
            .onChange(of: state.reveals) {
                guard isCurrent else { return position.scrollTo(y: openingOffset) }
                Theme.Motion.run(Theme.Motion.page) { position.scrollTo(y: openingOffset) }
            }
            .onChange(of: model.occurrences) { session.reloaded() }
            .onChange(of: model.reminderEntries) { session.reloaded() }
        }

        private var isCurrent: Bool {
            days.contains(phone.position.day)
                && !(hasPeek && phone.position.day == days.upperBound - 1)
        }
    }

    /// Non-observable box updated during scroll/drag to avoid view invalidation.
    private final class GridEdges {
        var scroll = EdgeScroll()
    }

    // MARK: - Headers & all-day

    /// Day header row; tapping a day in multi-day view or the peek column switches to single-day view.
    private struct PhoneGridHeader: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @ScaledMetric(relativeTo: .callout) private var height = Theme.Grid.headerHeight

        let days: Range<Day>
        let columns: DayColumns
        let peekDay: Day?

        var body: some View {
            WeekRowLayout(
                start: days.lowerBound, metrics: WeekRowMetrics(header: 0, line: height),
                columns: columns
            ) {
                ForEach(days) { day in
                    let isAlone = peekDay != nil && day != peekDay
                    let slot = WeekRowLayout.Slot.day(day)
                    if isAlone {
                        name(of: day).accessibilityAddTraits(.isHeader).weekSlot(slot)
                    } else {
                        name(of: day)
                            .contentShape(.rect)
                            .onTapGesture { phone.openDay(day) }
                            .accessibilityAddTraits([.isHeader, .isButton])
                            .accessibilityHint("Shows only this day")
                            .accessibilityAction { phone.openDay(day) }
                            // Hidden from VoiceOver because the adjacent page owns this day.
                            .accessibilityHidden(day == peekDay)
                            .weekSlot(slot)
                    }
                }
            }
            .frame(height: height)
            .contentShape(.rect)
            .touchDragsDays(of: nil)
            .accessibilityElement(children: .contain)
        }

        private func name(of day: Day) -> some View {
            let context = model.clock.context
            let today = model.clock.today
            let isToday = day == today
            let weekday = Text(context.format(day, context.style.weekday(.abbreviated)))
            return Group {
                if day == peekDay {
                    weekday.foregroundStyle(.dazeMuted)
                } else if peekDay != nil {
                    Group {
                        switch day {
                        case today: Text("Today")
                        case today + 1: Text("Tomorrow")
                        case today - 1: Text("Yesterday")
                        default: weekday
                        }
                    }
                    .font(Theme.Typeface.text(14, .bold, relativeTo: .callout))
                } else {
                    HStack(alignment: .firstTextBaseline, spacing: 5) {
                        Text(context.format(day, context.style.day()))
                            .font(Theme.Typeface.gridDay)
                            .foregroundStyle(isToday ? .dazeAccent : .dazeInk)
                        weekday
                            .fontWeight(isToday ? .bold : .medium)
                            .foregroundStyle(isToday ? .dazeInk : .dazeMuted)
                    }
                }
            }
            .font(Theme.Typeface.text(12, .semibold, relativeTo: .callout))
            .lineLimit(1)
            .minimumScaleFactor(0.7)
            .padding(.leading, day == peekDay ? Theme.Space.m : 13)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(PhoneDayWording.name(of: day, isToday: isToday, in: context))
        }
    }

    /// Expandable all-day/multi-day bar strip above the iOS time grid supporting touch-hold
    /// creation and dragging.
    private struct PhoneAllDayRow: View {
        private static let fewLines = 3

        @Environment(AppModel.self) private var model
        @Environment(PhoneGridState.self) private var state
        @Environment(GridDragSession.self) private var session
        @ScaledMetric(relativeTo: .subheadline) private var line = Theme.Grid.bar

        let days: Range<Day>
        let columns: DayColumns
        let peekDay: Day?

        var body: some View {
            let context = model.clock.context
            let occurrences = Dictionary(
                model.occurrences.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            let entries = model.reminderEntries.filter { $0.minute == nil }
            let reminders = Dictionary(
                entries.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            let row = WeekLayout(
                start: days.lowerBound, dayCount: days.count,
                items: model.occurrences.map { LayoutItem($0, in: context) }.filter(\.isBar)
                    + entries.map { LayoutItem($0, in: context) })
            let lines = state.showsAllAllDay ? row.laneCount : min(row.laneCount, Self.fewLines)
            let fitted = row.fitted(lines: lines)
            let metrics = WeekRowMetrics(
                header: 0, line: line, spacing: Theme.Grid.barSpacing)
            // Reserve an extra lane while dragging an all-day event.
            // Keep the extra all-day lane while dragging an all-day reminder over the grid so the
            // layout does not shift under the gesture.
            let isMoving = session.reminderDrag.map { $0.startedInAllDay || $0.shown.minute == nil }
            let room = lines + (session.dayDrag == nil && isMoving != true ? 0 : 1)
            WeekRowLayout(start: row.start, metrics: metrics, columns: columns) {
                ForEach(fitted.segments) { segment in
                    if let occurrence = occurrences[segment.id] {
                        let isPeek = row.start + segment.columns.lowerBound == peekDay
                        // Always round the leading edge because the hour gutter sits to the left
                        // rather than the screen edge.
                        PhoneEventChip(
                            occurrence: occurrence, segment: segment.startingHere, isPeek: isPeek)
                            .opacity(
                                occurrence.id == session.occurrence?.id
                                    ? Theme.Event.draggedOpacity : 1)
                            .touchDragsDays(of: occurrence, isEnabled: occurrence.canEdit)
                            .weekSlot(row.slot(of: segment.startingHere))
                    } else if let entry = reminders[segment.id] {
                        CalendarReminder(entry: entry, isPeek: entry.day == peekDay)
                            .touchDragsReminder(entry, isEnabled: entry.day != peekDay)
                            .weekSlot(row.slot(of: segment))
                    }
                }
                ForEach(row.days) { day in
                    let column = row.start.distance(to: day)
                    if fitted.hiddenCounts[column] > 0 {
                        PhoneMoreButton(count: fitted.hiddenCounts[column]) {
                            Theme.Motion.run { state.showsAllAllDay = true }
                        }
                        .weekSlot(.line(lines - 1, on: day))
                    }
                }
                AllDayDragPreview(row: row, lastLane: lines)
                AllDayReminderPreview(row: row, lastLane: lines)
            }
            .frame(height: CGFloat(room) * (metrics.line + metrics.spacing))
            // Background touch-drag target for creating new all-day events on empty space.
            .background {
                Color.clear.contentShape(.rect).touchDragsDays(of: nil)
            }
            .motion(Theme.Motion.slide, value: room)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("All-day events")
        }
    }

    nonisolated extension WeekLayout.Segment {
        fileprivate var startingHere: Self {
            var segment = self
            segment.continuesBefore = false
            return segment
        }
    }

    // MARK: - Timed grid

    private struct PhoneGridDays: View {
        /// Active touch-drag payload.
        private struct Grip {
            let kind: TimeDrag.Kind
            let occurrence: OccurrenceView?
            var reminder: ReminderEntry?
            let start: CGPoint
        }

        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(PhoneGridState.self) private var state
        @Environment(GridDragSession.self) private var session
        @State private var grip: Grip?
        /// Incremented when a drag begins to trigger haptic feedback.
        @State private var grips = 0

        let days: Range<Day>
        let peekDay: Day?
        let hourHeight: CGFloat
        let edges: GridEdges
        /// Scrolls the enclosing ScrollView to a new vertical offset during edge scrolling.
        let scroll: (CGFloat) -> Void

        var body: some View {
            let clock = model.clock
            let blocks = GridBlock.blocks(
                of: model.occurrences, on: days, hourHeight: hourHeight, in: clock.context)
            let reminders = ReminderStacks.place(
                model.reminderEntries, over: blocks.map(\.placed),
                in: TimeGridGeometry(days: days, width: 0, hourHeight: hourHeight))
            TimeGridLayout(
                days: days, hourHeight: hourHeight, peek: peekDay == nil ? nil : Theme.Phone.peek
            ) {
                ForEach(days) { day in
                    PhoneGridColumn(day: day, isPeek: day == peekDay)
                        .timeGridSlot(.column(day))
                }
                if days.contains(clock.today), clock.today != peekDay {
                    NowLine(hourHeight: hourHeight)
                        .timeGridSlot(.column(clock.today))
                }
                ForEach(blocks) { block in
                    let isPeek = block.placed.piece.day == peekDay
                    PhoneGridBlock(
                        block: block, hourHeight: hourHeight, isPeek: isPeek,
                        isSelected: block.occurrence.id == model.selectedOccurrenceID,
                        isDragged: block.occurrence.id == session.occurrence?.id
                    ) {
                        // Ignore tap if a drag gesture is active.
                        guard session.drag == nil else { return }
                        if isPeek { phone.openDay(block.placed.piece.day) } else { phone.open(block.occurrence) }
                    }
                    .transition(.grow)
                    .timeGridSlot(.block(block.placed))
                    .accessibilitySortPriority(priority(block.placed.piece))
                }
                ReminderGridChips(placed: reminders, days: days, peekDay: peekDay)
                TimeDragPreview(days: days, hourHeight: hourHeight)
                ReminderDragPreview(days: days, hourHeight: hourHeight)
                if session.occurrence == nil {
                    ForEach(blocks.filter { $0.occurrence.id == model.selectedOccurrenceID && $0.placed.piece.day != peekDay }) {
                        handles(for: $0)
                    }
                }
            }
            .contentShape(.rect)
            .gesture(
                TouchDrag(minimumDuration: TouchDrag.hold) { hold(at: $0, among: blocks, reminders) } moved: {
                    move(to: $0)
                } ended: {
                    letGo($0)
                }
            )
            .coordinateSpace(.timeGrid)
            .accessibilityElement(children: .contain)
            .task(id: grip != nil) {
                if grip != nil { await scrollAtEdges() }
            }
            .sensoryFeedback(.impact, trigger: grips)
            .sensoryFeedback(trigger: session.timeDrag?.span) { old, new in
                old != nil && new != nil ? .selection : nil
            }
            .sensoryFeedback(trigger: grip == nil ? nil : session.reminderDrag?.target) {
                old, new in old != nil && new != nil ? .selection : nil
            }
        }

        // MARK: Dragging

        private func hold(
            at location: CGPoint, among blocks: [GridBlock], _ reminders: [ReminderStacks.Placed]
        ) {
            // Hit-test reminders first since they render above event blocks.
            if let placed = session.geometry.reminder(at: location, among: reminders) {
                let entry = placed.entries[0]
                guard !placed.isMore, placed.day != peekDay, entry.reminder.canEdit else { return }
                take(Grip(kind: .move(WallSpan(start: 0, end: 0)), occurrence: nil, reminder: entry, start: location))
                return
            }
            let placed = session.geometry.block(at: location, among: blocks.map(\.placed))
            guard let block = blocks.first(where: { $0.placed == placed }) else {
                take(.createByTouch(minutes: state.newEventMinutes), nil, at: location)
                return
            }
            // Disallow dragging blocks in the narrow peek column.
            guard block.placed.piece.day != peekDay else { return }
            if block.occurrence.canEdit { take(.move(block.span), block.occurrence, at: location) }
        }

        private func take(_ kind: TimeDrag.Kind, _ occurrence: OccurrenceView?, at start: CGPoint) {
            take(Grip(kind: kind, occurrence: occurrence, start: start))
        }

        private func take(_ grip: Grip) {
            self.grip = grip
            grips += 1
            edges.scroll.contentHeight = 24 * hourHeight
            edges.scroll.take(at: grip.start)
            report(grip.start)
        }

        private func move(to location: CGPoint) {
            if grip?.reminder != nil, location.y < edges.scroll.visible.lowerBound {
                // Pause edge auto-scrolling when dragging a reminder over the all-day drop zone.
                edges.scroll.letGo()
            } else {
                edges.scroll.move(to: location)
            }
            report(location)
        }

        private func report(_ location: CGPoint) {
            guard let grip else { return }
            if let reminder = grip.reminder {
                session.update(reminder, isInGrid: true, from: grip.start, to: location, in: model)
                return
            }
            session.update(grip.kind, grip.occurrence, from: grip.start, to: location, in: model)
        }

        private func letGo(_ outcome: TouchDrag.Outcome) {
            guard grip != nil else { return }
            grip = nil
            edges.scroll.letGo()
            switch outcome {
            case .finished: session.end(in: model)
            case .interrupted: session.gestureStopped(session.gestureCount)
            }
        }

        /// Timer-driven edge auto-scroll loop while a touch drag is held near the top or bottom edge.
        private func scrollAtEdges() async {
            var last = ContinuousClock.now
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(8))
                let now = ContinuousClock.now
                if let location = edges.scroll.advance(seconds: (now - last) / .seconds(1)) {
                    scroll(edges.scroll.visible.lowerBound)
                    report(location)
                }
                last = now
            }
        }

        /// Top and bottom resize handles displayed for the selected timed event.
        private func handles(for block: GridBlock) -> some View {
            let piece = block.placed.piece
            return Color.clear
                .overlay(alignment: .topTrailing) {
                    if !piece.continuesBefore { handle(.resizeStart(block.span), block).offset(y: -22) }
                }
                .overlay(alignment: .bottomLeading) {
                    if !piece.continuesAfter { handle(.resizeEnd(block.span), block).offset(y: 22) }
                }
                .timeGridSlot(.block(block.placed))
                .accessibilityHidden(true)
        }

        private func handle(_ kind: TimeDrag.Kind, _ block: GridBlock) -> some View {
            Circle()
                .fill(.dazeCard)
                .strokeBorder(.dazeAccent, lineWidth: 2)
                .frame(width: 12, height: 12)
                .frame(width: 44, height: 44)
                .contentShape(.rect)
                .gesture(
                    // Short hold threshold (80 ms) so handles drag readily while still allowing
                    // vertical scroll gestures.
                    TouchDrag(minimumDuration: 0.08) {
                        take(kind, block.occurrence, at: $0)
                    } moved: {
                        move(to: $0)
                    } ended: {
                        letGo($0)
                    })
        }

        /// VoiceOver sort priority: left-to-right by day, then top-to-bottom by start minute.
        private func priority(_ piece: WallSpan.Piece) -> Double {
            Double(piece.day.distance(to: days.upperBound) * 10_000 - piece.start)
        }
    }

    private struct PhoneGridColumn: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        let day: Day
        let isPeek: Bool

        var body: some View {
            Rectangle()
                .fill(day == model.clock.today ? .dazeToday : .dazeLane)
                .padding(.leading, Theme.Grid.gap / 2)
                .padding(.trailing, isPeek ? 0 : Theme.Grid.gap / 2)
                .contentShape(.rect)
                .onTapGesture {
                    model.selectedOccurrenceID = nil
                    if isPeek { phone.openDay(day) }
                }
                .accessibilityHidden(true)
        }
    }

    private struct PhoneGridBlock: View {
        @Environment(AppModel.self) private var model

        let block: GridBlock
        let hourHeight: CGFloat
        let isPeek: Bool
        let isSelected: Bool
        let isDragged: Bool
        let open: () -> Void

        var body: some View {
            let occurrence = block.occurrence
            let piece = block.placed.piece
            let isLast = block.placed.column + block.placed.width == block.placed.columnCount
            let height = TimeGridGeometry(
                days: piece.day..<piece.day + 1, width: 0, hourHeight: hourHeight
            ).blockHeight(of: piece)
            EventBlock(
                title: isPeek ? "" : occurrence.displayTitle, hex: occurrence.color,
                treatment: occurrence.treatment, time: isPeek ? "" : block.time,
                location: isPeek ? nil : occurrence.location,
                isSelected: isSelected && !isDragged && !isPeek,
                isPast: occurrence.isPast(nowMs: model.clock.now().ms), height: height,
                continuesBefore: piece.continuesBefore, continuesAfter: piece.continuesAfter)
                // Extend past the trailing screen edge so peek blocks clip cleanly.
                .padding(.trailing, isPeek && isLast ? -24 : 0)
                .opacity(isDragged ? Theme.Event.draggedOpacity : 1)
                .onTapGesture(perform: open)
                .phoneEventAccessibility(occurrence)
                // Hidden from VoiceOver because the adjacent page owns this day.
                .accessibilityHidden(isPeek)
        }
    }
#endif
