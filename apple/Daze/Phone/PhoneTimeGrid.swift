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
                    days: days, hourHeight: hourHeight,
                    openingOffset: openingOffset(for: days), offset: state.offset)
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

    /// What the pages have in common.
    @Observable
    final class PhoneGridState {
        /// How far down the hours the person scrolled, once it came to rest. Every page goes
        /// there. Nil until something was scrolled.
        var offset: CGFloat?
        var newEventMinutes = 60
        var showsAllAllDay = false
    }

    private struct PhoneGridPage: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(PhoneGridState.self) private var state
        @Environment(\.layoutDirection) private var layoutDirection
        @ScaledMetric(relativeTo: .caption) private var labelWidth: CGFloat = 50
        @State private var session = GridDragSession()
        @State private var position: ScrollPosition
        @State private var edges = GridEdges()

        let days: Range<Day>
        let hourHeight: CGFloat
        /// Where the page opens before the person has scrolled any.
        let openingOffset: CGFloat

        init(
            days: Range<Day>, hourHeight: CGFloat, openingOffset: CGFloat, offset: CGFloat?
        ) {
            self.days = days
            self.hourHeight = hourHeight
            self.openingOffset = openingOffset
            position = ScrollPosition(y: offset ?? openingOffset)
        }

        var body: some View {
            VStack(spacing: 0) {
                PhoneGridHeader(days: days)
                    .padding(.leading, labelWidth)
                HStack(alignment: .top, spacing: 0) {
                    AllDayLabel().frame(width: labelWidth, alignment: .trailing)
                    PhoneAllDayRow(days: days)
                }
                Rectangle().fill(.gridEdge).frame(height: Theme.Space.hairline)
                ScrollView {
                    HStack(alignment: .top, spacing: 0) {
                        HourLabels(hourHeight: hourHeight).frame(width: labelWidth)
                        PhoneGridDays(days: days, hourHeight: hourHeight, edges: edges) { y in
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
            }
            .environment(session)
            .onAppear {
                session.geometry = TimeGridGeometry(
                    days: days, width: session.geometry.width, hourHeight: hourHeight,
                    isRightToLeft: layoutDirection == .rightToLeft)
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

        private var isCurrent: Bool { days.contains(phone.position.day) }
    }

    /// Written while scrolling and dragging, so it must not be something views observe.
    private final class GridEdges {
        var scroll = EdgeScroll()
    }

    // MARK: - Above the hours

    private struct AllDayLabel: View {
        @ScaledMetric(relativeTo: .caption) private var line = Theme.Month.line

        var body: some View {
            Text("all-day", comment: "Beside the row of events that last all day.")
                .font(Theme.Typeface.hour)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .minimumScaleFactor(0.7)
                // Beside the first line of events.
                .frame(height: line + Theme.Space.xs)
                .padding(.top, Theme.Space.xs)
                .padding(.trailing, Theme.Space.m)
                .accessibilityHidden(true)
        }
    }

    /// The names of the days, in one line. Among several days, a tap opens one on its own.
    private struct PhoneGridHeader: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        let days: Range<Day>

        var body: some View {
            HStack(spacing: 0) {
                ForEach(days) { day in
                    if days.count == 1 {
                        name(of: day).accessibilityAddTraits(.isHeader)
                    } else {
                        Button { phone.openDay(day) } label: { name(of: day) }
                            .buttonStyle(.plain)
                            .accessibilityHint("Shows only this day")
                    }
                }
            }
            .frame(minHeight: 40)
        }

        private func name(of day: Day) -> some View {
            let context = model.clock.context
            let isToday = day == model.clock.today
            let style = context.style.day()
            return Text(
                context.format(
                    day,
                    days.count == 1
                        ? style.weekday(.wide).month(.wide) : style.weekday(.abbreviated))
            )
            .font(.subheadline.weight(isToday ? .semibold : .medium))
            .lineLimit(1)
            .minimumScaleFactor(0.7)
            .foregroundStyle(isToday ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
            .padding(.horizontal, Theme.Space.m)
            .padding(.vertical, Theme.Space.xs)
            .background { if isToday { Capsule().fill(.dazeAccent) } }
            .frame(maxWidth: .infinity)
            .contentShape(.rect)
            .accessibilityLabel(PhoneDayWording.name(of: day, isToday: isToday, in: context))
        }
    }

    /// All-day and multi-day events. A few lines, or all of them after a tap on "+N more", and
    /// below them an empty one, so that every day has room to hold a finger on for a new event.
    private struct PhoneAllDayRow: View {
        private static let fewLines = 3

        @Environment(AppModel.self) private var model
        @Environment(PhoneGridState.self) private var state
        @Environment(GridDragSession.self) private var session
        @ScaledMetric(relativeTo: .caption) private var line = Theme.Month.line

        let days: Range<Day>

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
                header: Theme.Space.xs, line: line + Theme.Space.xs,
                spacing: Theme.Month.lineSpacing)
            WeekRowLayout(metrics: metrics, dayCount: row.dayCount) {
                ForEach(fitted.segments) { segment in
                    if let occurrence = occurrences[segment.id] {
                        PhoneEventChip(occurrence: occurrence, segment: segment)
                            .opacity(
                                occurrence.id == session.occurrence?.id
                                    ? Theme.Event.draggedOpacity : 1)
                            // A page of one day has no other day to go to.
                            .touchDragsDays(
                                of: occurrence, isEnabled: occurrence.canEdit && days.count > 1)
                            .weekSlot(segment.slot)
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
            .frame(
                height: metrics.header + CGFloat(lines + 1) * (metrics.line + metrics.spacing)
                    + Theme.Space.xxs)
            // Behind the events, so it only gets the touches they don't.
            .background {
                Color.clear.contentShape(.rect).touchDragsDays(of: nil)
            }
            .coordinateSpace(.allDaySection)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("All-Day Events")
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
        /// Goes up each time something was taken hold of, for the tap that is felt.
        @State private var grips = 0

        let days: Range<Day>
        let hourHeight: CGFloat
        let edges: GridEdges
        /// Puts another height of the grid at the top of the screen.
        let scroll: (CGFloat) -> Void

        var body: some View {
            let clock = model.clock
            let blocks = GridBlock.blocks(
                of: model.occurrences, on: days, hourHeight: hourHeight, in: clock.context)
            TimeGridLayout(days: days, hourHeight: hourHeight) {
                ForEach(days) { day in
                    PhoneGridColumn(day: day, isOnlyDay: days.count == 1)
                        .timeGridSlot(.column(days.lowerBound.distance(to: day)))
                }
                ForEach(blocks) { block in
                    PhoneGridBlock(
                        block: block, hourHeight: hourHeight,
                        isSelected: block.occurrence.id == model.selectedOccurrenceID,
                        isDragged: block.occurrence.id == session.occurrence?.id
                    ) {
                        // The finger that let go of an event isn't tapping it.
                        if session.drag == nil { phone.open(block.occurrence) }
                    }
                    .timeGridSlot(.block(block.placed))
                    .accessibilitySortPriority(priority(block.placed.piece))
                }
                if days.contains(clock.today) {
                    NowLine(hourHeight: hourHeight)
                        .timeGridSlot(.column(days.lowerBound.distance(to: clock.today)))
                }
                TimeDragPreview(days: days, hourHeight: hourHeight)
                if session.occurrence == nil {
                    ForEach(blocks.filter { $0.occurrence.id == model.selectedOccurrenceID }) {
                        handles(for: $0)
                    }
                }
            }
            .background { HourLines(hourHeight: hourHeight).fill(.gridRow) }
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
                .fill(.background)
                .strokeBorder(.dazeAccentInk, lineWidth: 2)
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

        let day: Day
        let isOnlyDay: Bool

        var body: some View {
            let wash: DayWash.Kind =
                if isOnlyDay {
                    .plain
                } else if day == model.clock.today {
                    .today
                } else {
                    model.clock.context.isWeekend(day) ? .weekend : .plain
                }
            Rectangle().fill(.dayWash(wash))
                .overlay(alignment: .leading) {
                    Rectangle().fill(.gridColumn).frame(width: Theme.Space.hairline)
                }
                .contentShape(.rect)
                .onTapGesture { model.selectedOccurrenceID = nil }
                .accessibilityHidden(true)
        }
    }

    private struct PhoneGridBlock: View {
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
                treatment: occurrence.treatment, time: block.time, location: occurrence.location,
                isSelected: isSelected && !isDragged, height: height,
                continuesBefore: piece.continuesBefore, continuesAfter: piece.continuesAfter)
                .opacity(isDragged ? Theme.Event.draggedOpacity : 1)
                .onTapGesture(perform: open)
                .phoneEventAccessibility(occurrence)
        }
    }
#endif
