import SwiftUI

/// The sizes a month's week row is built from.
nonisolated struct WeekRowMetrics: Equatable, Sendable {
    /// Space at the top of a day for its number.
    var header: CGFloat
    var line: CGFloat
    var spacing: CGFloat = 2

    /// How many lines fit in a row of this height, leaving a little space at the bottom.
    func lines(inHeight height: CGFloat) -> Int {
        max(1, Int(((height - header - 2) / (line + spacing)).rounded(.down)))
    }
}

/// Places a week's day cells and event chips. It works from each child's columns and line,
/// so resizing the window moves chips without rebuilding any views.
nonisolated struct WeekRowLayout: Layout {
    enum Slot: Equatable, Sendable {
        /// The full height of one day.
        case day(Int)
        /// A line across some days. `flushLeading` and `flushTrailing` reach the edge of the
        /// day, for bars that carry on into another week.
        case line(Int, columns: ClosedRange<Int>, flushLeading: Bool, flushTrailing: Bool)
    }

    struct SlotKey: LayoutValueKey {
        static let defaultValue = Slot.day(0)
    }

    let metrics: WeekRowMetrics
    var columns = DayColumns(count: 7)
    /// The space on both sides of a line that starts and ends in this row.
    var lineInset: CGFloat = Theme.Grid.gap / 2

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        proposal.replacingUnspecifiedDimensions()
    }

    func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) {
        func edge(_ column: Int) -> CGFloat { columns.edge(column, in: bounds.width) }
        for subview in subviews {
            var frame: CGRect
            switch subview[SlotKey.self] {
            case .day(let column):
                frame = CGRect(
                    x: edge(column), y: 0, width: edge(column + 1) - edge(column),
                    height: bounds.height)
            case .line(let line, let columns, let flushLeading, let flushTrailing):
                let left = edge(columns.lowerBound) + (flushLeading ? 0 : lineInset)
                let right = edge(columns.upperBound + 1) - (flushTrailing ? 0 : lineInset)
                frame = CGRect(
                    x: left, y: metrics.header + CGFloat(line) * (metrics.line + metrics.spacing),
                    width: max(0, right - left), height: metrics.line)
            }
            frame = frame.offsetBy(dx: bounds.minX, dy: bounds.minY)
            subview.place(at: frame.origin, proposal: ProposedViewSize(frame.size))
        }
    }
}

extension View {
    func weekSlot(_ slot: WeekRowLayout.Slot) -> some View {
        layoutValue(key: WeekRowLayout.SlotKey.self, value: slot)
    }
}

nonisolated extension WeekLayout.Segment {
    var slot: WeekRowLayout.Slot {
        .line(
            lane, columns: columns, flushLeading: continuesBefore, flushTrailing: continuesAfter)
    }
}
