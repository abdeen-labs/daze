#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// The day view and the views of several days: pages of columns with 24 hours that scroll.
    struct PhoneTimeGrid: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @ScaledMetric(relativeTo: .caption) private var scaledHour = Theme.Grid.hourHeight

        /// Stops growing where the text in the grid does.
        private var hourHeight: CGFloat { min(scaledHour, Theme.Grid.hourHeight * 1.4) }
        @State private var state = PhoneGridState()

        var body: some View {
            let position = phone.position
            let count = position.columnCount ?? 1
            DayPager(position: position, context: model.clock.context) { first in
                let days = first..<first + count
                PhoneGridPage(
                    // A day on its own shows the beginning of the next one.
                    days: count == 1 ? first..<first + 2 : days, hasPeek: count == 1,
                    hourHeight: hourHeight, openingOffset: openingOffset(for: days),
                    offset: state.offset)
            }
            // Pages with another number of days are other pages.
            .id(count)
            .environment(state)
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
        /// The last day is there only to say what comes next; see `DayColumns.peek`.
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
                // One space for both, so an event can be dragged from or drawn in either.
                .coordinateSpace(.allDaySection)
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
                            // The pages beside this one follow, as after any other scrolling.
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
                    // Without what the bars cover.
                    let height = geometry.containerSize.height - geometry.contentInsets.bottom
                    return top...top + max(0, height)
                } action: { _, visible in
                    edges.scroll.visible = visible.lowerBound..<visible.upperBound
                }
                .onScrollPhaseChange { _, phase, context in
                    if phase == .idle, isCurrent { state.offset = context.geometry.contentOffset.y }
                }
                .scrollIndicators(.hidden)
                // The days keep their round tops while what is on them scrolls.
                .mask {
                    LaneTops(columns: columns, leading: labelWidth)
                        .flipsForRightToLeftLayoutDirection(true)
                        .ignoresSafeArea()
                }
            }
            .environment(session)
            .onAppear {
                session.geometry = TimeGridGeometry(
                    days: days, width: session.geometry.width, hourHeight: hourHeight,
                    isRightToLeft: layoutDirection == .rightToLeft,
                    peek: hasPeek ? Theme.Phone.peek : nil)
            }
            .onChange(of: hourHeight) { session.geometry.hourHeight = hourHeight }
            .onChange(of: state.offset) { if !isCurrent { position.scrollTo(y: state.offset ?? openingOffset) } }
            .onChange(of: phone.revealRequests) {
                if isCurrent {
                    state.offset = nil
                    withAnimation { position.scrollTo(y: openingOffset) }
                }
            }
            .onChange(of: model.occurrences) { session.reloaded() }
        }

        private var isCurrent: Bool {
            days.contains(phone.position.day)
                && !(hasPeek && phone.position.day == days.upperBound - 1)
        }
    }

    /// Written while scrolling and dragging, so it must not be something views observe.
    private final class GridEdges {
        var scroll = EdgeScroll()
    }

    // MARK: - Above the hours

    /// The names of the days. A tap on one among several, or on the next one, opens it on its own.
    private struct PhoneGridHeader: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @ScaledMetric(relativeTo: .callout) private var height = Theme.Grid.headerHeight

        let days: Range<Day>
        let columns: DayColumns
        let peekDay: Day?

        var body: some View {
            WeekRowLayout(metrics: WeekRowMetrics(header: 0, line: height), columns: columns) {
                ForEach(days) { day in
                    let isAlone = peekDay != nil && day != peekDay
                    let slot = WeekRowLayout.Slot.day(days.lowerBound.distance(to: day))
                    if isAlone {
                        name(of: day).accessibilityAddTraits(.isHeader).weekSlot(slot)
                    } else {
                        name(of: day)
                            .contentShape(.rect)
                            .onTapGesture { phone.openDay(day) }
                            .accessibilityAddTraits([.isHeader, .isButton])
                            .accessibilityHint("Shows only this day")
                            .accessibilityAction { phone.openDay(day) }
                            // The next page says it.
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

    /// All-day and multi-day events: a few lines, or all of them after a tap on "+N more".
    /// Holding a finger here or on the names of the days makes a new one.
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
            let row = WeekLayout(
                start: days.lowerBound, dayCount: days.count,
                items: model.occurrences.map { LayoutItem($0, in: context) }.filter(\.isBar))
            let lines = state.showsAllAllDay ? row.laneCount : min(row.laneCount, Self.fewLines)
            let fitted = row.fitted(lines: lines)
            let metrics = WeekRowMetrics(
                header: 0, line: line, spacing: Theme.Grid.barSpacing)
            // What is being dragged gets a line of its own when it needs one.
            let room = lines + (session.dayDrag == nil ? 0 : 1)
            WeekRowLayout(metrics: metrics, columns: columns) {
                ForEach(fitted.segments) { segment in
                    if let occurrence = occurrences[segment.id] {
                        let isPeek = row.start + segment.columns.lowerBound == peekDay
                        // Round at the beginning even when it began earlier, because the hours
                        // are there and not the edge of the screen.
                        PhoneEventChip(
                            occurrence: occurrence, segment: segment.startingHere, isPeek: isPeek)
                            .opacity(
                                occurrence.id == session.occurrence?.id
                                    ? Theme.Event.draggedOpacity : 1)
                            .touchDragsDays(of: occurrence, isEnabled: occurrence.canEdit)
                            .weekSlot(segment.startingHere.slot)
                    }
                }
                ForEach(row.days) { day in
                    let column = row.start.distance(to: day)
                    if fitted.hiddenCounts[column] > 0 {
                        PhoneMoreButton(count: fitted.hiddenCounts[column]) {
                            withAnimation { state.showsAllAllDay = true }
                        }
                        .weekSlot(
                            .line(
                                lines - 1, columns: column...column, flushLeading: false,
                                flushTrailing: false))
                    }
                }
                AllDayDragPreview(row: row, lastLane: lines)
            }
            .frame(height: CGFloat(room) * (metrics.line + metrics.spacing))
            // Behind the events, so it only gets the touches they don't.
            .background {
                Color.clear.contentShape(.rect).touchDragsDays(of: nil)
            }
            .animation(Theme.Motion.slide, value: room)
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

    // MARK: - The hours

    private struct PhoneGridDays: View {
        /// What a finger took hold of.
        private struct Grip {
            let kind: TimeDrag.Kind
            let occurrence: OccurrenceView?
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
        /// Puts another height of the grid at the top of the screen.
        let scroll: (CGFloat) -> Void

        var body: some View {
            let clock = model.clock
            let blocks = GridBlock.blocks(
                of: model.occurrences, on: days, hourHeight: hourHeight, in: clock.context)
            TimeGridLayout(
                days: days, hourHeight: hourHeight, peek: peekDay == nil ? nil : Theme.Phone.peek
            ) {
                ForEach(days) { day in
                    PhoneGridColumn(day: day, isPeek: day == peekDay)
                        .timeGridSlot(.column(days.lowerBound.distance(to: day)))
                }
                if days.contains(clock.today), clock.today != peekDay {
                    NowLine(hourHeight: hourHeight)
                        .timeGridSlot(.column(days.lowerBound.distance(to: clock.today)))
                }
                ForEach(blocks) { block in
                    let isPeek = block.placed.piece.day == peekDay
                    PhoneGridBlock(
                        block: block, hourHeight: hourHeight, isPeek: isPeek,
                        isSelected: block.occurrence.id == model.selectedOccurrenceID,
                        isDragged: block.occurrence.id == session.occurrence?.id
                    ) {
                        // The finger that let go of an event isn't tapping it.
                        guard session.drag == nil else { return }
                        if isPeek { phone.openDay(block.placed.piece.day) } else { phone.open(block.occurrence) }
                    }
                    .timeGridSlot(.block(block.placed))
                    .accessibilitySortPriority(priority(block.placed.piece))
                }
                TimeDragPreview(days: days, hourHeight: hourHeight)
                if session.occurrence == nil {
                    ForEach(blocks.filter { $0.occurrence.id == model.selectedOccurrenceID && $0.placed.piece.day != peekDay }) {
                        handles(for: $0)
                    }
                }
            }
            .contentShape(.rect)
            .gesture(
                TouchDrag(minimumDuration: TouchDrag.hold) { hold(at: $0, among: blocks) } moved: {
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
        }

        // MARK: Dragging

        private func hold(at location: CGPoint, among blocks: [GridBlock]) {
            let placed = session.geometry.block(at: location, among: blocks.map(\.placed))
            guard let block = blocks.first(where: { $0.placed == placed }) else {
                take(.createByTouch(minutes: state.newEventMinutes), nil, at: location)
                return
            }
            // Too little of it shows to take hold of.
            guard block.placed.piece.day != peekDay else { return }
            if block.occurrence.canEdit { take(.move(block.span), block.occurrence, at: location) }
        }

        private func take(_ kind: TimeDrag.Kind, _ occurrence: OccurrenceView?, at start: CGPoint) {
            grip = Grip(kind: kind, occurrence: occurrence, start: start)
            grips += 1
            edges.scroll.contentHeight = 24 * hourHeight
            edges.scroll.take(at: start)
            report(start)
        }

        private func move(to location: CGPoint) {
            edges.scroll.move(to: location)
            report(location)
        }

        private func report(_ location: CGPoint) {
            guard let grip else { return }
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

        /// For as long as something is held. A finger that rests at an edge reports nothing, so
        /// this goes by the clock.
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

        /// The ends of the event that was last held, to drag to another time.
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
                    // Short, because a handle is only there to be dragged, but not zero, so
                    // that scrolling can begin on one.
                    TouchDrag(minimumDuration: 0.08) {
                        take(kind, block.occurrence, at: $0)
                    } moved: {
                        move(to: $0)
                    } ended: {
                        letGo($0)
                    })
        }

        /// Reads day by day, and each day from the top. Higher goes first.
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
                // Goes on past the edge of the screen, which cuts it off.
                .padding(.trailing, isPeek && isLast ? -24 : 0)
                .opacity(isDragged ? Theme.Event.draggedOpacity : 1)
                .onTapGesture(perform: open)
                .phoneEventAccessibility(occurrence)
                // The next page has it.
                .accessibilityHidden(isPeek)
        }
    }
#endif
