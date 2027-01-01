import SwiftUI

/// Places the day columns and event blocks of the time grid. Like `WeekRowLayout`, it works
/// from each child's own numbers, so resizing the window moves blocks without rebuilding
/// any views. Days outside `days` are placed beyond the edges, which is where they go while a
/// week narrows to one of its days.
nonisolated struct TimeGridLayout: Layout {
    enum Slot: Equatable, Sendable {
        /// The full height of one day.
        case column(Day)
        case block(OverlapLayout.Placed)
        case reminder(ReminderStacks.Placed)
    }

    struct SlotKey: LayoutValueKey {
        static let defaultValue = Slot.column(Day(number: 0))
    }

    let days: Range<Day>
    let hourHeight: CGFloat
    var wideDay: Day?
    var density = GridDensity.regular

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        CGSize(width: proposal.width ?? 0, height: hourHeight * 24)
    }

    func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) {
        let geometry = TimeGridGeometry(
            days: days, width: bounds.width, hourHeight: hourHeight, wideDay: wideDay,
            density: density)
        for subview in subviews {
            let frame: CGRect
            switch subview[SlotKey.self] {
            case .column(let day):
                let index = days.lowerBound.distance(to: day)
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
