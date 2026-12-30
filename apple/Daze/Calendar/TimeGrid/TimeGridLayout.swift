import SwiftUI

/// Places the day columns and event blocks of the time grid. Like `WeekRowLayout`, it works
/// from each child's own numbers, so resizing the window moves blocks without rebuilding
/// any views.
nonisolated struct TimeGridLayout: Layout {
    enum Slot: Equatable, Sendable {
        /// The full height of one day, counted from 0.
        case column(Int)
        case block(OverlapLayout.Placed)
        case reminder(ReminderStacks.Placed)
    }

    struct SlotKey: LayoutValueKey {
        static let defaultValue = Slot.column(0)
    }

    let days: Range<Day>
    let hourHeight: CGFloat
    var wideDay: Day?
    var peek: CGFloat?

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        CGSize(width: proposal.width ?? 0, height: hourHeight * 24)
    }

    func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) {
        let geometry = TimeGridGeometry(
            days: days, width: bounds.width, hourHeight: hourHeight, wideDay: wideDay,
            peek: peek)
        for subview in subviews {
            let frame: CGRect
            switch subview[SlotKey.self] {
            case .column(let index):
                let left = geometry.edge(index)
                frame = CGRect(
                    x: left, y: 0, width: geometry.edge(index + 1) - left, height: bounds.height)
            case .block(let placed):
                frame = geometry.frame(of: placed)
            case .reminder(let placed):
                frame = geometry.frame(of: placed)
            }
            subview.place(
                at: CGPoint(x: bounds.minX + frame.minX, y: bounds.minY + frame.minY),
                proposal: ProposedViewSize(frame.size))
        }
    }
}

extension View {
    func timeGridSlot(_ slot: TimeGridLayout.Slot) -> some View {
        layoutValue(key: TimeGridLayout.SlotKey.self, value: slot)
    }
}
