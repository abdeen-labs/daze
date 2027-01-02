import SwiftUI

/// Continuous vertical week scroller shared by macOS and iOS month views.
/// Renders only rows within a small buffer around the viewport.
struct WeekScroller<Row: View>: View {
    /// First day of the top visible row; updating it scrolls to that week.
    let top: Day
    /// Incrementing this re-aligns the scroll offset to `top` after a partial scroll.
    let requests: Int
    /// Invoked with the new top row start day during user scrolling.
    let onScroll: (Day) -> Void
    /// Where touch scrolling comes to rest: on whole months, one per flick, or on any week when nil.
    var monthsToRestOn: DateContext?
    /// Builds the row view for a week given its start day and row height.
    @ViewBuilder let row: (Day, CGFloat) -> Row

    var body: some View {
        GeometryReader { proxy in
            let rowHeight = proxy.size.height / CGFloat(MonthScroll.rows)
            if rowHeight > 0 {
                WeekRows(
                    top: top, requests: requests, rowHeight: rowHeight, onScroll: onScroll,
                    monthsToRestOn: monthsToRestOn, row: row)
                    // Rebuild when the user's first-day-of-week preference changes.
                    .id(top.weekday)
            }
        }
    }
}

private struct WeekRows<Row: View>: View {
    private struct Place: Equatable {
        var week: Day
        var rowHeight: CGFloat
    }

    @State private var column: WeekColumn
    @State private var scroll: ScrollPosition
    /// Current top week and row height tracked from scroll geometry.
    @State private var place: Place
    @State private var drawn: Range<Day>
    /// Non-nil during programmatic scrolls so intermediate weeks are not reported as user scrolls.
    @State private var destination: Day?

    private let top: Day
    private let requests: Int
    private let rowHeight: CGFloat
    private let onScroll: (Day) -> Void
    private let monthsToRestOn: DateContext?
    private let row: (Day, CGFloat) -> Row

    init(
        top: Day, requests: Int, rowHeight: CGFloat, onScroll: @escaping (Day) -> Void,
        monthsToRestOn: DateContext?, row: @escaping (Day, CGFloat) -> Row
    ) {
        self.top = top
        self.requests = requests
        self.rowHeight = rowHeight
        self.onScroll = onScroll
        self.monthsToRestOn = monthsToRestOn
        self.row = row
        column = WeekColumn(around: top)
        scroll = ScrollPosition()
        place = Place(week: top, rowHeight: rowHeight)
        drawn = WeekColumn.rows(around: top)
    }

    var body: some View {
        ScrollView(.vertical) {
            ZStack(alignment: .top) {
                Color.clear.frame(height: CGFloat(column.count) * rowHeight)
                ForEach(Array(stride(from: drawn.lowerBound, to: drawn.upperBound, by: 7)), id: \.self) { week in
                    row(week, rowHeight)
                        .frame(height: rowHeight)
                        .offset(y: column.offset(of: week, rowHeight: rowHeight))
                }
            }
        }
        .restingOnWeeks(of: column, rowHeight: rowHeight, months: monthsToRestOn)
        // Initial anchor is centered because macOS ignores programmatic offsets set before first layout.
        .defaultScrollAnchor(.center, for: .initialOffset)
        .scrollPosition($scroll)
        .scrollIndicators(.never)
        .onScrollGeometryChange(for: Place.self) { [column, rowHeight] geometry in
            Place(
                week: column.week(
                    at: geometry.contentOffset.y + geometry.contentInsets.top, rowHeight: rowHeight),
                rowHeight: rowHeight)
        } action: { _, new in
            moved(to: new)
        }
        .onScrollPhaseChange { _, phase in
            switch phase {
            // Cancel programmatic scroll tracking when user interaction begins.
            case .tracking, .interacting: destination = nil
            case .idle:
                if destination == nil, !column.hasRoom(around: place.week) { jump(to: place.week) }
            default: break
            }
        }
        .fadesRowEdges(rowHeight: rowHeight)
        .onChange(of: top) { if top != place.week { go(to: top) } }
        .onChange(of: requests) { go(to: top) }
        .onChange(of: destination) { if destination == nil { settle() } }
        .task(id: destination) {
            guard let week = destination else { return }
            try? await Task.sleep(for: .milliseconds(600))
            guard !Task.isCancelled else { return }
            if place.week != week {
                // A change of height stops a scroll partway.
                scroll.scrollTo(y: column.offset(of: week, rowHeight: place.rowHeight))
                try? await Task.sleep(for: .milliseconds(100))
                guard !Task.isCancelled else { return }
            }
            destination = nil
        }
    }

    private func moved(to new: Place) {
        guard new.rowHeight == place.rowHeight else {
            // Preserve the top week when viewport height changes. It counts as a programmatic scroll,
            // because the old offset can be reported once more afterward.
            let week = destination ?? place.week
            place.rowHeight = new.rowHeight
            destination = week
            scroll.scrollTo(y: column.offset(of: week, rowHeight: new.rowHeight))
            return
        }
        place.week = new.week
        if destination == nil { settle() }
    }

    private func settle() {
        drawn = WeekColumn.rows(around: place.week)
        if place.week != top { onScroll(place.week) }
    }

    /// Scrolls to nearby weeks (within 8 weeks). For distant ones, jumps close and scrolls the rest.
    private func go(to week: Day, hasJumped: Bool = false) {
        let weeks = place.week.distance(to: week) / 7
        guard !Theme.Motion.isReduced else { return jump(to: week) }
        guard abs(weeks) <= 8, column.hasRoom(around: week) else {
            guard !hasJumped else { return jump(to: week) }
            jump(to: week - 7 * MonthScroll.rows * weeks.signum())
            Task {
                // The scroll view has to take the first position before it moves to the second.
                try? await Task.sleep(for: .milliseconds(20))
                go(to: top, hasJumped: true)
            }
            return
        }
        let (from, to) = (WeekColumn.rows(around: place.week), WeekColumn.rows(around: week))
        drawn = min(from.lowerBound, to.lowerBound)..<max(from.upperBound, to.upperBound)
        destination = week
        withAnimation(abs(weeks) > 1 ? Theme.Motion.page : Theme.Motion.slide) {
            scroll.scrollTo(y: column.offset(of: week, rowHeight: rowHeight))
        }
    }

    private func jump(to week: Day) {
        if !column.hasRoom(around: week) { column = WeekColumn(around: week) }
        drawn = WeekColumn.rows(around: week)
        destination = week
        scroll.scrollTo(y: column.offset(of: week, rowHeight: rowHeight))
    }
}

private extension View {
    /// Snaps scroll rest positions to week boundaries on iOS. Disabled on macOS because
    /// scroll-target snapping intercepts each mouse-wheel notch and reverts small scrolls.
    @ViewBuilder func restingOnWeeks(
        of column: WeekColumn, rowHeight: CGFloat, months: DateContext?
    ) -> some View {
        #if os(macOS)
            self
        #else
            scrollTargetBehavior(WeekSnap(column: column, rowHeight: rowHeight, months: months))
        #endif
    }
}

#if os(iOS)
    private nonisolated struct WeekSnap: ScrollTargetBehavior {
        let column: WeekColumn
        let rowHeight: CGFloat
        let months: DateContext?

        func updateTarget(_ target: inout ScrollTarget, context: TargetContext) {
            if let months {
                let start = column.week(at: context.originalTarget.rect.minY, rowHeight: rowHeight)
                let end = column.week(at: target.rect.minY, rowHeight: rowHeight)
                let week = MonthScroll.rest(from: start, to: end, in: months)
                target.rect.origin.y = column.offset(of: week, rowHeight: rowHeight)
                return
            }
            target.rect.origin.y = (target.rect.minY / rowHeight).rounded() * rowHeight
        }
    }
#endif
