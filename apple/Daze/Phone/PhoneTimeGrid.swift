#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// iOS day, 3-day, and week time grid; the hour gutter stays fixed while horizontal swipes
    /// page the day columns.
    struct PhoneTimeGrid: View {
        @Environment(AppModel.self) private var model
        @ScaledMetric(relativeTo: .caption) private var scaledHour = Theme.Grid.hourHeight

        /// Snapshot of the displayed position, preserved while this view transitions out.
        let position: PhonePosition
        let state: PhoneGridState

        /// Clamps scaled hour height to match the grid's Dynamic Type ceiling.
        private var hourHeight: CGFloat { min(scaledHour, Theme.Grid.hourHeight * 1.4) }

        var body: some View {
            PhoneGridPages(
                position: position, state: state, hourHeight: hourHeight,
                openingOffset: openingOffset)
                .dynamicTypeSize(...DynamicTypeSize.xLarge)
        }

        private var openingOffset: CGFloat {
            let clock = model.clock
            let minute = clock.context.wallMinutes(at: clock.now())
            let now =
                position.page(in: clock.context).contains(clock.today)
                ? minute - WallSpan.minutes(at: clock.today, minute: 0) : nil
            return CGFloat(TimeGridGeometry.openingMinute(now: now)) / 60 * hourHeight
        }
    }

    private struct PhoneGridPages: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.layoutDirection) private var layoutDirection
        @ScaledMetric(relativeTo: .caption) private var labelWidth = Theme.Grid.labelWidth
        @State private var session = GridDragSession()
        @State private var scroll: ScrollPosition
        @State private var edges = GridEdges()

        let position: PhonePosition
        let state: PhoneGridState
        let hourHeight: CGFloat
        /// Default vertical scroll offset used on initial load and after explicit day navigation.
        let openingOffset: CGFloat

        init(
            position: PhonePosition, state: PhoneGridState, hourHeight: CGFloat,
            openingOffset: CGFloat
        ) {
            self.position = position
            self.state = state
            self.hourHeight = hourHeight
            self.openingOffset = openingOffset
            // Initialize `ScrollPosition` here; setting it after init is ignored until the first
            // layout pass.
            scroll = ScrollPosition(y: state.offset ?? openingOffset)
        }

        var body: some View {
            let context = model.clock.context
            let days = position.page(in: context)
            // Single-day view reserves trailing width for the adjacent day peek.
            let isAlone = position.columnCount == 1
            let peek = isAlone ? Theme.Phone.peek : 0
            VStack(spacing: 0) {
                VStack(spacing: Theme.Space.xxs) {
                    pages(peek: peek) { PhoneAllDayRow(days: $0) }
                    pages(peek: peek) { PhoneGridHeader(days: $0, isAlone: isAlone) }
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
                        )
                        .frame(width: labelWidth)
                        pages(peek: peek) {
                            PhoneGridDays(days: $0, hourHeight: hourHeight, edges: edges) { y in
                                scroll.scrollTo(y: y)
                            }
                        }
                        .onGeometryChange(for: CGFloat.self, of: \.size.width) {
                            session.geometry.width = $0 - peek
                        }
                    }
                }
                .scrollPosition($scroll)
                .onScrollGeometryChange(for: ClosedRange<CGFloat>.self) { geometry in
                    let top = geometry.contentOffset.y
                    // Exclude bottom safe-area/dock inset from visible scroll height.
                    let height = geometry.containerSize.height - geometry.contentInsets.bottom
                    return top...top + max(0, height)
                } action: { _, visible in
                    edges.scroll.visible = visible.lowerBound..<visible.upperBound
                    session.scrolled = max(0, visible.lowerBound)
                    if state.offset != nil { state.offset = visible.lowerBound }
                }
                .onScrollPhaseChange { _, phase, context in
                    if phase == .interacting { state.offset = context.geometry.contentOffset.y }
                }
                .scrollIndicators(.hidden)
                // Mask top corners of day columns during vertical scrolling so corners move with
                // each page.
                .mask {
                    HStack(spacing: 0) {
                        Rectangle().frame(width: labelWidth)
                        pages(peek: peek) {
                            LaneTops(
                                columns: DayColumns(
                                    count: $0.lowerBound.distance(to: $0.upperBound)))
                                .flipsForRightToLeftLayoutDirection(true)
                        }
                    }
                    // Ignore vertical safe area only; ignoring horizontal edges would misalign the cutouts with the columns.
                    .ignoresSafeArea(edges: .vertical)
                }
            }
            .swipesPages(of: phone.travel, margin: labelWidth + peek) {
                !session.isActive && session.drag == nil
            } turn: {
                phone.turn(by: $0)
            }
            .motion(Theme.Motion.page, value: phone.travel.page)
            .motion(
                model.isShowingEdit || session.isActive ? nil : Theme.Motion.slide,
                value: model.reloads)
            .motion(
                session.isActive ? nil : Theme.Motion.slide, value: model.reminders.reloads)
            .environment(session)
            .environment(state)
            .onChange(of: days, initial: true) {
                session.cancel()
                session.geometry.days = days
                session.geometry.isRightToLeft = layoutDirection == .rightToLeft
            }
            .onChange(of: hourHeight, initial: true) { session.geometry.hourHeight = hourHeight }
            .onChange(of: phone.revealRequests) {
                state.offset = nil
                Theme.Motion.run(Theme.Motion.page) { scroll.scrollTo(y: openingOffset) }
            }
            .onChange(of: model.occurrences) { session.reloaded() }
            .onChange(of: model.reminderEntries) { session.reloaded() }
            .task(id: model.settingsRevision) {
                let settings = try? await model.engine.run { try $0.appSettings() }
                if let settings { state.newEventMinutes = Int(settings.defaultEventMinutes) }
            }
        }

        private func pages(
            peek: CGFloat, @ViewBuilder content: @escaping (Range<Day>) -> some View
        ) -> some View {
            Pages(travel: phone.travel, peek: peek, open: { phone.turn(by: $0) }) { offset in
                content(position.turned(by: offset).page(in: model.clock.context))
            }
        }
    }

    /// Shared state preserved across iOS day, 3-day, and week time-grid views.
    @Observable
    final class PhoneGridState {
        /// User-adjusted vertical scroll offset, or nil while using the default opening offset.
        @ObservationIgnored var offset: CGFloat?
        var newEventMinutes = 60
        var showsAllAllDay = false
    }

    /// Non-observable box updated during scroll/drag to avoid view invalidation.
    private final class GridEdges {
        var scroll = EdgeScroll()
    }

    // MARK: - Headers & all-day

    /// Day header row; tapping a day in multi-day view switches to single-day view.
    private struct PhoneGridHeader: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.isCurrentPage) private var isCurrentPage
        @ScaledMetric(relativeTo: .callout) private var height = Theme.Grid.headerHeight

        let days: Range<Day>
        let isAlone: Bool

        var body: some View {
            WeekRowLayout(
                start: days.lowerBound, metrics: WeekRowMetrics(header: 0, line: height),
                columns: DayColumns(count: days.lowerBound.distance(to: days.upperBound))
            ) {
                ForEach(days) { day in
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
                if isAlone, !isCurrentPage {
                    // Peeking adjacent pages have limited width, so show only the abbreviated weekday.
                    weekday.foregroundStyle(.dazeMuted)
                } else if isAlone {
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
            .padding(.leading, Theme.Grid.gap / 2 + Theme.Event.barInset)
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
            WeekRowLayout(
                start: row.start, metrics: metrics, columns: DayColumns(count: days.count)
            ) {
                ForEach(fitted.segments) { segment in
                    if let occurrence = occurrences[segment.id] {
                        // Always round the leading edge because the hour gutter sits to the left
                        // rather than the screen edge.
                        PhoneEventChip(
                            occurrence: occurrence, segment: segment.startingHere)
                            .opacity(
                                occurrence.id == session.occurrence?.id
                                    ? Theme.Event.draggedOpacity : 1)
                            .touchDragsDays(of: occurrence, isEnabled: occurrence.canEdit)
                            .weekSlot(row.slot(of: segment.startingHere))
                    } else if let entry = reminders[segment.id] {
                        CalendarReminder(entry: entry, place: .allDay)
                            .touchDragsReminder(entry)
                            .weekSlot(row.slot(of: segment))
                    }
                }
                ForEach(row.days) { day in
                    let column = row.start.distance(to: day)
                    if fitted.hiddenCounts[column] > 0 {
                        PhoneMoreButton(
                            count: fitted.hiddenCounts[column], inset: Theme.Event.barInset
                        ) {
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
            TimeGridLayout(days: days, hourHeight: hourHeight) {
                ForEach(days) { day in
                    PhoneGridColumn(day: day, hasLines: days.count == 1)
                        .timeGridSlot(.column(day))
                }
                if days.contains(clock.today) {
                    NowLine(hourHeight: hourHeight)
                        .timeGridSlot(.column(clock.today))
                }
                ForEach(blocks) { block in
                    PhoneGridBlock(
                        block: block, hourHeight: hourHeight,
                        isSelected: block.occurrence.id == model.selectedOccurrenceID,
                        isDragged: block.occurrence.id == session.occurrence?.id
                    ) {
                        // Ignore tap if a drag gesture is active.
                        if session.drag == nil { phone.open(block.occurrence) }
                    }
                    .transition(.grow)
                    .timeGridSlot(.block(block.placed))
                    .accessibilitySortPriority(priority(block.placed.piece))
                }
                ReminderGridChips(placed: reminders, days: days)
                TimeDragPreview(days: days, hourHeight: hourHeight)
                ReminderDragPreview(days: days, hourHeight: hourHeight)
                if session.occurrence == nil {
                    ForEach(blocks.filter { $0.occurrence.id == model.selectedOccurrenceID }) {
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
                guard !placed.isMore, entry.reminder.canEdit else { return }
                take(Grip(kind: .move(WallSpan(start: 0, end: 0)), occurrence: nil, reminder: entry, start: location))
                return
            }
            let placed = session.geometry.block(at: location, among: blocks.map(\.placed))
            guard let block = blocks.first(where: { $0.placed == placed }) else {
                take(.createByTouch(minutes: state.newEventMinutes), nil, at: location)
                return
            }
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

        let day: Day
        let hasLines: Bool

        var body: some View {
            Rectangle()
                .fill(day == model.clock.today ? .dazeToday : .dazeLane)
                .overlay { if hasLines { HourLines() } }
                .padding(.horizontal, Theme.Grid.gap / 2)
                .contentShape(.rect)
                .onTapGesture { model.selectedOccurrenceID = nil }
                .accessibilityHidden(true)
        }
    }

    private struct PhoneGridBlock: View {
        @Environment(AppModel.self) private var model

        let block: GridBlock
        let hourHeight: CGFloat
        let isSelected: Bool
        let isDragged: Bool
        let open: () -> Void

        var body: some View {
            let occurrence = block.occurrence
            let piece = block.placed.piece
            let height = TimeGridGeometry(
                days: piece.day..<piece.day + 1, width: 0, hourHeight: hourHeight
            ).blockHeight(of: piece)
            EventBlock(
                title: occurrence.displayTitle, hex: occurrence.color,
                treatment: occurrence.treatment, time: block.time,
                location: occurrence.location,
                isSelected: isSelected && !isDragged,
                isPast: occurrence.isPast(nowMs: model.clock.now().ms), height: height,
                continuesBefore: piece.continuesBefore, continuesAfter: piece.continuesAfter)
                .opacity(isDragged ? Theme.Event.draggedOpacity : 1)
                .onTapGesture(perform: open)
                .phoneEventAccessibility(occurrence)
        }
    }
#endif
