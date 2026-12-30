import SwiftUI

/// Week rows that scroll up and down without end, for the month view of both platforms. It
/// draws only the rows near the screen.
struct WeekScroller<Row: View>: View {
    /// The first day of the top row. Changing it scrolls there.
    let top: Day
    /// Changing it lines the top row up again after the user stopped between two weeks.
    let requests: Int
    /// Called with the new top row while the user scrolls.
    let onScroll: (Day) -> Void
    /// The row of the week that starts on a day, at a height.
    @ViewBuilder let row: (Day, CGFloat) -> Row

    var body: some View {
        GeometryReader { proxy in
            let rowHeight = proxy.size.height / CGFloat(MonthScroll.rows)
            if rowHeight > 0 {
                WeekRows(
                    top: top, requests: requests, rowHeight: rowHeight, onScroll: onScroll,
                    row: row)
                    // Rows start on another weekday once the user changes the first one.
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

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var column: WeekColumn
    @State private var scroll: ScrollPosition
    /// What is on screen, at which size.
    @State private var place: Place
    @State private var drawn: Range<Day>
    /// Set while the view scrolls by itself, so the weeks it passes don't count as the user's.
    @State private var destination: Day?

    private let top: Day
    private let requests: Int
    private let rowHeight: CGFloat
    private let onScroll: (Day) -> Void
    private let row: (Day, CGFloat) -> Row

    init(
        top: Day, requests: Int, rowHeight: CGFloat, onScroll: @escaping (Day) -> Void,
        row: @escaping (Day, CGFloat) -> Row
    ) {
        self.top = top
        self.requests = requests
        self.rowHeight = rowHeight
        self.onScroll = onScroll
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
        .restingOnWeeks(rowHeight: rowHeight)
        // The week to open on is in the middle. A Mac ignores an offset set before the first layout.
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
            // The user takes over.
            case .tracking, .interacting: destination = nil
            case .idle:
                if destination == nil, !column.hasRoom(around: place.week) { jump(to: place.week) }
            default: break
            }
        }
        .onChange(of: top) { if top != place.week { go(to: top) } }
        .onChange(of: requests) { go(to: top) }
        .onChange(of: destination) { if destination == nil { settle() } }
        .task(id: destination) {
            guard destination != nil else { return }
            try? await Task.sleep(for: .milliseconds(450))
            if !Task.isCancelled { destination = nil }
        }
    }

    private func moved(to new: Place) {
        guard new.rowHeight == place.rowHeight else {
            // The window changed its size, which must not change the week at the top.
            place.rowHeight = new.rowHeight
            scroll.scrollTo(y: column.offset(of: destination ?? place.week, rowHeight: new.rowHeight))
            return
        }
        place.week = new.week
        if destination == nil { settle() }
    }

    private func settle() {
        drawn = WeekColumn.rows(around: place.week)
        if place.week != top { onScroll(place.week) }
    }

    /// Slides to a week nearby, and jumps to one farther away.
    private func go(to week: Day) {
        let weeks = abs(place.week.distance(to: week)) / 7
        guard weeks <= 8, !reduceMotion, column.hasRoom(around: week) else { return jump(to: week) }
        let (from, to) = (WeekColumn.rows(around: place.week), WeekColumn.rows(around: week))
        drawn = min(from.lowerBound, to.lowerBound)..<max(from.upperBound, to.upperBound)
        destination = week
        withAnimation(Theme.Motion.slide) {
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
    /// On iPhone, a swipe comes to rest with a whole week at the top. A Mac applies this to
    /// every notch of a mouse wheel, and pulls small scrolls back to where they began.
    @ViewBuilder func restingOnWeeks(rowHeight: CGFloat) -> some View {
        #if os(macOS)
            self
        #else
            scrollTargetBehavior(WeekSnap(rowHeight: rowHeight))
        #endif
    }
}

#if os(iOS)
    private nonisolated struct WeekSnap: ScrollTargetBehavior {
        let rowHeight: CGFloat

        func updateTarget(_ target: inout ScrollTarget, context: TargetContext) {
            target.rect.origin.y = (target.rect.minY / rowHeight).rounded() * rowHeight
        }
    }
#endif
