#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// iOS day and week time grid; the hour gutter stays fixed while horizontal swipes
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
            GeometryReader { proxy in
                PhoneGridPages(
                    position: position, isWide: proxy.size.width >= PhonePosition.wideWidth,
                    state: state, hourHeight: hourHeight,
                    openingOffset: openingOffset)
            }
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
        @Environment(\.verticalSizeClass) private var verticalSize
        @ScaledMetric(relativeTo: .caption) private var labelScale: CGFloat = 1
        @State private var session = GridDragSession()
        @State private var scroll: ScrollPosition
        @State private var edges = GridEdges()
        /// Width of the day columns.
        @State private var gridWidth: CGFloat = 0
        /// Total container height, including the all-day section.
        @State private var height: CGFloat = 0

        let position: PhonePosition
        let isWide: Bool
        let state: PhoneGridState
        let hourHeight: CGFloat
        /// Default vertical scroll offset used on initial load and after explicit day navigation.
        let openingOffset: CGFloat

        init(
            position: PhonePosition, isWide: Bool, state: PhoneGridState, hourHeight: CGFloat,
            openingOffset: CGFloat
        ) {
            self.position = position
            self.isWide = isWide
            self.state = state
            self.hourHeight = hourHeight
            self.openingOffset = openingOffset
            // Initialize `ScrollPosition` here; setting it after init is ignored until the first
            // layout pass.
            scroll = ScrollPosition(y: state.offset ?? openingOffset)
        }

        var body: some View {
            let days = position.page(in: model.clock.context)
            let columns = DayColumns(count: days.count)
            let width = density.labelWidth * labelScale
            VStack(spacing: 0) {
                VStack(spacing: Theme.Space.xxs) {
                    // Single-day view already shows the date in the navigation header.
                    if days.count > 1 { pages { PhoneGridHeader(days: $0) } }
                    pages { PhoneAllDayRow(days: $0, fewLines: fewLines, tallest: height * 0.4) }
                }
                // Shared coordinate space so all-day drag gestures span both the bars and day headers.
                .coordinateSpace(.allDaySection)
                .onGeometryChange(for: CGFloat.self, of: \.size.height) {
                    session.allDayHeight = $0
                }
                .padding(.leading, width)
                .overlay(alignment: .bottomLeading) {
                    if isShort { PhoneAllDayGutter(days: days, fewLines: fewLines).frame(width: width) }
                }
                ScrollView {
                    HStack(alignment: .top, spacing: 0) {
                        HourLabels(
                            hourHeight: hourHeight, showsNow: days.contains(model.clock.today)
                        )
                        .frame(width: width)
                        pages {
                            PhoneGridDays(
                                geometry: TimeGridGeometry(
                                    days: $0, width: gridWidth, hourHeight: hourHeight,
                                    density: density),
                                edges: edges
                            ) { y in
                                scroll.scrollTo(y: y)
                            }
                            .equatable()
                        }
                        .onGeometryChange(for: CGFloat.self, of: \.size.width) {
                            gridWidth = $0
                            session.geometry.width = $0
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
                // Fade only the top when the floating dock covers the bottom; fade both edges in
                // compact height.
                .fadesScrollEdges(isShort ? .all : .top)
                .background {
                    pages { DayLanes(days: $0, columns: columns) }
                        .padding(.leading, width)
                        .ignoresSafeArea(edges: .bottom)
                }
            }
            .padding(.trailing, density == .compact ? Theme.Space.xxs : Theme.Space.m)
            .onGeometryChange(for: CGFloat.self, of: \.size.height) { height = $0 }
            .environment(\.gridDensity, density)
            .swipesPages(of: phone.travel, margin: width) {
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
                state.showsAllAllDay = false
                session.geometry.days = days
                session.geometry.density = density
                session.geometry.isRightToLeft = layoutDirection == .rightToLeft
            }
            .onChange(of: hourHeight, initial: true) { session.geometry.hourHeight = hourHeight }
            .onChange(of: phone.revealRequests) {
                if state.keepsOffset { return }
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

        /// Uses compact density for narrow 7-day phone layouts and regular density otherwise.
        private var density: GridDensity {
            position.columnCount == 1 || isWide ? .regular : .compact
        }

        /// True in compact vertical size class (landscape on iPhone).
        private var isShort: Bool { verticalSize == .compact }

        /// Maximum visible all-day rows before collapsing the remainder into "+N more".
        private var fewLines: Int { isShort ? 1 : 3 }

        private func pages(
            @ViewBuilder content: @escaping (Range<Day>) -> some View
        ) -> some View {
            Pages(travel: phone.travel, keepsNeighbors: true) { offset in
                content(position.turned(by: offset).page(in: model.clock.context))
            }
        }
    }

    /// Shared state preserved across iOS day and week time-grid views.
    @Observable
    final class PhoneGridState {
        /// User-adjusted vertical scroll offset, or nil while using the default opening offset.
        @ObservationIgnored var offset: CGFloat?
        /// Preserves the current scroll offset when drilling into a single day from week view.
        @ObservationIgnored var keepsOffset = false
        var newEventMinutes = 60
        var showsAllAllDay = false
    }

    /// Non-observable box updated during scroll/drag to avoid view invalidation.
    private final class GridEdges {
        var scroll = EdgeScroll()
    }

    // MARK: - Headers & all-day

    /// Weekday header strip for multi-day grids; tapping a day switches to single-day view.
    private struct PhoneGridHeader: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.gridDensity) private var density
        @ScaledMetric(relativeTo: .callout) private var scale: CGFloat = 1

        let days: Range<Day>

        var body: some View {
            let height = (density == .compact ? 48 : Theme.Grid.headerHeight) * scale
            WeekRowLayout(
                start: days.lowerBound, metrics: WeekRowMetrics(header: 0, line: height),
                columns: DayColumns(count: days.count)
            ) {
                ForEach(days) { day in
                    let isToday = day == model.clock.today
                    Group {
                        if density == .compact {
                            compactName(of: day, isToday: isToday)
                        } else {
                            name(of: day, isToday: isToday)
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .contentShape(.rect)
                    .onTapGesture { phone.openDay(day) }
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(
                        PhoneDayWording.name(of: day, isToday: isToday, in: model.clock.context))
                    .accessibilityAddTraits([.isHeader, .isButton])
                    .accessibilityHint("Shows only this day")
                    .accessibilityAction { phone.openDay(day) }
                    .weekSlot(.day(day))
                }
            }
            .frame(height: height)
            .contentShape(.rect)
            .touchDragsDays(of: nil)
            .accessibilityElement(children: .contain)
        }

        /// Compact stacked header with narrow weekday symbol above the day number.
        private func compactName(of day: Day, isToday: Bool) -> some View {
            let context = model.clock.context
            return VStack(spacing: 1) {
                Text(context.format(day, context.style.weekday(.narrow)))
                    .font(Theme.Typeface.text(9, .semibold, relativeTo: .callout))
                    .foregroundStyle(isToday ? .dazeAccent : .dazeMuted)
                Text(context.format(day, context.style.day()))
                    .font(Theme.Typeface.heading(15, relativeTo: .callout))
                    .foregroundStyle(isToday ? .dazeOnAccent : .dazeInk)
                    .frame(width: 30 * scale, height: 28 * scale)
                    .background { Pill().fill(.dazeAccent).opacity(isToday ? 1 : 0) }
            }
            .fixedSize()
        }

        private func name(of day: Day, isToday: Bool) -> some View {
            let context = model.clock.context
            return HStack(alignment: .firstTextBaseline, spacing: 5) {
                Text(context.format(day, context.style.day()))
                    .font(Theme.Typeface.gridDay)
                    .foregroundStyle(isToday ? .dazeAccent : .dazeInk)
                Text(context.format(day, context.style.weekday(.abbreviated)))
                    .font(Theme.Typeface.text(12, isToday ? .bold : .medium, relativeTo: .callout))
                    .foregroundStyle(isToday ? .dazeInk : .dazeMuted)
            }
            .lineLimit(1)
            .minimumScaleFactor(0.7)
            .padding(.leading, Theme.Grid.gap / 2 + Theme.Event.barInset)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    extension AppModel {
        /// Computes the stacked all-day layout of events and untimed reminders for `days`.
        fileprivate func allDayRow(on days: Range<Day>) -> WeekLayout {
            let context = clock.context
            return WeekLayout(
                start: days.lowerBound, dayCount: days.count,
                items: occurrences.mayTouch(days, in: context)
                    .map { LayoutItem($0, in: context) }.filter(\.isBar)
                    + reminderEntries.filter { $0.minute == nil }.map { LayoutItem($0, in: context) })
        }
    }

    /// Overflow count button ("+N") shown in the leading gutter in compact vertical height.
    private struct PhoneAllDayGutter: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneGridState.self) private var state
        @Environment(\.gridDensity) private var density
        @ScaledMetric(relativeTo: .subheadline) private var scale: CGFloat = 1

        let days: Range<Day>
        let fewLines: Int

        var body: some View {
            let hidden = model.allDayRow(on: days).segments.count { $0.lane >= fewLines }
            if hidden > 0, !state.showsAllAllDay {
                Button {
                    Theme.Motion.run { state.showsAllAllDay = true }
                } label: {
                    Text(verbatim: "+\(hidden)")
                        .font(density.eventFont)
                        .fontWeight(.semibold)
                        .foregroundStyle(.dazeMuted)
                        .lineLimit(1)
                        .minimumScaleFactor(0.7)
                        .padding(.trailing, Theme.Grid.labelGap)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .trailing)
                        .contentShape(.rect)
                }
                .buttonStyle(.plain)
                .frame(height: density.bar * scale)
                .padding(.bottom, density.barSpacing)
                .accessibilityLabel(
                    Text(
                        "^[\(hidden) more item](inflect: true)",
                        comment: "VoiceOver: count of hidden events and reminders on a day."))
            }
        }
    }

    /// All-day and multi-day bar section above the iOS time grid, supporting touch-drag creation
    /// and editing. Expands via "+N more" and scrolls once it exceeds `tallest`.
    private struct PhoneAllDayRow: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneGridState.self) private var state
        @Environment(GridDragSession.self) private var session
        @Environment(\.gridDensity) private var density
        @ScaledMetric(relativeTo: .subheadline) private var scale: CGFloat = 1

        let days: Range<Day>
        let fewLines: Int
        /// Maximum height for the expanded all-day section before enabling vertical scrolling.
        let tallest: CGFloat

        var body: some View {
            let occurrences = Dictionary(
                model.occurrences.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            let reminders = Dictionary(
                model.reminderEntries.filter { $0.minute == nil }.map { ($0.id, $0) },
                uniquingKeysWith: { first, _ in first })
            let row = model.allDayRow(on: days)
            let isExpanded = state.showsAllAllDay && row.laneCount > fewLines
            let lines = isExpanded ? row.laneCount : min(row.laneCount, fewLines)
            let fitted = fitted(row, lines: lines)
            let metrics = WeekRowMetrics(
                header: 0, line: density.bar * scale, spacing: density.barSpacing)
            let step = metrics.line + metrics.spacing
            // Reserve an extra lane while dragging an all-day event.
            // Keep the extra all-day lane while dragging an all-day reminder over the grid so the
            // layout does not shift under the gesture.
            let isMoving = session.reminderDrag.map { $0.startedInAllDay || $0.shown.minute == nil }
            let room = lines + (session.dayDrag == nil && isMoving != true ? 0 : 1)
            let height = CGFloat(room) * step
            VStack(spacing: 0) {
                ScrollView {
                    WeekRowLayout(
                        start: row.start, metrics: metrics, columns: DayColumns(count: days.count),
                        lineInset: density.gap / 2, continuingInset: density.gap / 2
                    ) {
                        ForEach(fitted.segments) { segment in
                            if let occurrence = occurrences[segment.id] {
                                PhoneEventChip(occurrence: occurrence, segment: segment)
                                    .opacity(
                                        occurrence.id == session.occurrence?.id
                                            ? Theme.Event.draggedOpacity : 1)
                                    .touchDragsDays(of: occurrence, isEnabled: occurrence.canEdit)
                                    .weekSlot(row.slot(of: segment))
                            } else if let entry = reminders[segment.id] {
                                CalendarReminder(entry: entry, place: .allDay)
                                    .touchDragsReminder(entry)
                                    .weekSlot(row.slot(of: segment))
                            }
                        }
                        ForEach(row.days) { day in
                            let count = fitted.hiddenCounts[row.start.distance(to: day)]
                            if count > 0 {
                                PhoneMoreButton(count: count, inset: density.barInset) {
                                    Theme.Motion.run { state.showsAllAllDay = true }
                                }
                                .weekSlot(.line(lines - 1, on: day))
                            }
                        }
                        AllDayDragPreview(row: row, lastLane: lines)
                        AllDayReminderPreview(row: row, lastLane: lines)
                    }
                    .frame(height: height)
                    // Background touch-drag target for creating new all-day events on empty space.
                    .background {
                        Color.clear.contentShape(.rect).touchDragsDays(of: nil)
                    }
                    // Apply the accessibility container to the inner layout so VoiceOver still
                    // traverses the bars.
                    .accessibilityElement(children: .contain)
                    .accessibilityLabel("All-day events")
                }
                .scrollIndicators(.hidden)
                .scrollBounceBehavior(.basedOnSize)
                .fadesScrollEdges()
                .frame(height: isExpanded ? min(height, tallest) : height)
                if isExpanded {
                    Button {
                        Theme.Motion.run { state.showsAllAllDay = false }
                    } label: {
                        Text("Show less")
                            .font(density.eventFont)
                            .fontWeight(.semibold)
                            .foregroundStyle(.dazeMuted)
                            .padding(.leading, density.gap / 2 + density.barInset)
                            .frame(maxWidth: .infinity, minHeight: 32, alignment: .leading)
                            .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                }
            }
            .environment(\.fadesContinuingBars, true)
            .motion(Theme.Motion.slide, value: room)
        }

        /// In single-line mode, `PhoneAllDayGutter` displays the overflow count so row 0 keeps all
        /// its items.
        private func fitted(_ row: WeekLayout, lines: Int) -> WeekLayout.Fitted {
            guard fewLines == 1, lines == 1 else { return row.fitted(lines: lines) }
            return WeekLayout.Fitted(
                segments: row.segments.filter { $0.lane == 0 },
                hiddenCounts: Array(repeating: 0, count: row.dayCount))
        }
    }

    // MARK: - Timed grid

    /// Equatable so a page turn, which builds every page again, skips pages whose days stay the same.
    private struct PhoneGridDays: View, Equatable {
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

        let geometry: TimeGridGeometry
        let edges: GridEdges
        /// Scrolls the enclosing ScrollView to a new vertical offset during edge scrolling.
        let scroll: (CGFloat) -> Void

        nonisolated static func == (a: Self, b: Self) -> Bool { a.geometry == b.geometry }

        var body: some View {
            let clock = model.clock
            let (days, hourHeight) = (geometry.days, geometry.hourHeight)
            let contents = GridContents(
                model.occurrences, model.reminderEntries, in: geometry, context: clock.context,
                keeping: model.keptInGrid)
            let blocks = contents.blocks
            TimeGridLayout(days: days, hourHeight: hourHeight, density: geometry.density) {
                ForEach(days) { day in
                    PhoneGridColumn(hasLines: days.count == 1)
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
                    .equatable()
                    .transition(.grow)
                    .timeGridSlot(.block(block.placed))
                    .accessibilitySortPriority(geometry.priority(of: block.placed.piece))
                }
                ReminderGridChips(placed: contents.reminders, days: days)
                MoreBlocks(
                    more: contents.more, geometry: geometry,
                    open: days.count == 1 ? nil : { openDay($0.day) })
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
                TouchDrag(minimumDuration: TouchDrag.hold) { hold(at: $0, among: contents) } moved: {
                    move(to: $0)
                } ended: {
                    letGo($0)
                }
            )
            .motion(Theme.Motion.slide, value: contents.more.map { $0.occurrences.map(\.id) })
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

        /// Switches to single-day view for `day` while preserving the current vertical scroll
        /// offset.
        private func openDay(_ day: Day) {
            state.offset = edges.scroll.visible.lowerBound
            state.keepsOffset = true
            phone.openDay(day)
            // Clear after the transition updates the day view's scroll position.
            Task { state.keepsOffset = false }
        }

        // MARK: Dragging

        private func hold(at location: CGPoint, among contents: GridContents) {
            guard session.geometry.block(at: location, among: contents.more.map(\.placed)) == nil
            else { return }
            // Hit-test reminders first since they render above event blocks.
            if let placed = session.geometry.reminder(at: location, among: contents.reminders) {
                let entry = placed.entries[0]
                guard !placed.isMore, entry.reminder.canEdit else { return }
                take(
                    Grip(
                        kind: .move(WallSpan(start: 0, end: 0)), occurrence: nil, reminder: entry,
                        start: location))
                return
            }
            let placed = session.geometry.block(at: location, among: contents.blocks.map(\.placed))
            guard let block = contents.blocks.first(where: { $0.placed == placed }) else {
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
            edges.scroll.contentHeight = 24 * geometry.hourHeight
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
    }

    /// Interactive day-column background; visual lane chrome is rendered by `DayLanes`.
    private struct PhoneGridColumn: View {
        @Environment(AppModel.self) private var model

        let hasLines: Bool

        var body: some View {
            Color.clear
                .overlay { if hasLines { HourLines() } }
                .padding(.horizontal, Theme.Grid.gap / 2)
                .contentShape(.rect)
                .onTapGesture { model.selectedOccurrenceID = nil }
                .accessibilityHidden(true)
        }
    }

    /// Equatable so a reload redraws only the events that changed.
    private struct PhoneGridBlock: View, Equatable {
        @Environment(AppModel.self) private var model

        let block: GridBlock
        let hourHeight: CGFloat
        let isSelected: Bool
        let isDragged: Bool
        let open: () -> Void

        nonisolated static func == (a: Self, b: Self) -> Bool {
            a.block == b.block && a.hourHeight == b.hourHeight && a.isSelected == b.isSelected
                && a.isDragged == b.isDragged
        }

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
