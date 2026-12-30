import SwiftUI

/// Vertical layout metrics for a week row.
nonisolated struct WeekRowMetrics: Equatable, Sendable {
    /// Top header height reserved for the day number.
    var header: CGFloat
    var line: CGFloat
    var spacing: CGFloat = 2

    /// Maximum number of event lanes that fit within `height`.
    func lines(inHeight height: CGFloat) -> Int {
        max(1, Int(((height - header - 2) / (line + spacing)).rounded(.down)))
    }
}

/// Custom layout placing day cells and event lanes by column/line slot so resizing repositions
/// chips without rebuilding views.
nonisolated struct WeekRowLayout: Layout {
    enum Slot: Equatable, Sendable {
        /// Full-height day column slot.
        case day(Int)
        /// Event lane spanning `columns`; `flushLeading`/`flushTrailing` extend to column edges
        /// for cross-week continuations.
        case line(Int, columns: ClosedRange<Int>, flushLeading: Bool, flushTrailing: Bool)
    }

    struct SlotKey: LayoutValueKey {
        static let defaultValue = Slot.day(0)
    }

    let metrics: WeekRowMetrics
    var columns = DayColumns(count: 7)
    /// Horizontal inset applied to non-continuing lane edges.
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
