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

/// Custom layout placing day cells and event lanes by day and line so resizing repositions chips
/// without rebuilding views. Days outside the row are placed beyond its edges, which is where they
/// go while a week narrows to one of its days.
nonisolated struct WeekRowLayout: Layout {
    enum Slot: Equatable, Sendable {
        /// Full-height day column slot.
        case day(Day)
        /// Event lane spanning `days`; `flushLeading`/`flushTrailing` mark the sides where the
        /// event continues, which are inset by `continuingInset`.
        case line(Int, days: ClosedRange<Day>, flushLeading: Bool, flushTrailing: Bool)
    }

    struct SlotKey: LayoutValueKey {
        static let defaultValue = Slot.day(Day(number: 0))
    }

    /// The first day of the row.
    let start: Day
    let metrics: WeekRowMetrics
    var columns = DayColumns(count: 7)
    /// Horizontal inset applied to non-continuing lane edges.
    var lineInset: CGFloat = Theme.Grid.gap / 2
    /// Horizontal inset applied to continuing lane edges; by default they reach the column edge.
    var continuingInset: CGFloat = 0

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        proposal.replacingUnspecifiedDimensions()
    }

    func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) {
        func edge(_ day: Day) -> CGFloat {
            columns.edge(start.distance(to: day), in: bounds.width)
        }
        for subview in subviews {
            var frame: CGRect
            switch subview[SlotKey.self] {
            case .day(let day):
                frame = CGRect(
                    x: edge(day), y: 0, width: edge(day + 1) - edge(day),
                    height: bounds.height)
            case .line(let line, let days, let flushLeading, let flushTrailing):
                let left = edge(days.lowerBound) + (flushLeading ? continuingInset : lineInset)
                let right = edge(days.upperBound + 1) - (flushTrailing ? continuingInset : lineInset)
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

nonisolated extension WeekLayout {
    func slot(of segment: Segment, lane: Int? = nil) -> WeekRowLayout.Slot {
        .line(
            lane ?? segment.lane,
            days: start + segment.columns.lowerBound...start + segment.columns.upperBound,
            flushLeading: segment.continuesBefore, flushTrailing: segment.continuesAfter)
    }
}

nonisolated extension WeekRowLayout.Slot {
    /// A line within one day.
    static func line(_ line: Int, on day: Day) -> Self {
        .line(line, days: day...day, flushLeading: false, flushTrailing: false)
    }
}
