import CoreGraphics
import Foundation

/// A drag in the time grid and the span it leads to. Plain functions of two positions, so
/// the gestures only have to say where the pointer went down and where it is now.
nonisolated struct TimeDrag: Equatable, Sendable {
    enum Kind: Equatable, Sendable {
        /// Dragging across empty space.
        case create
        /// Pressing on empty space with a finger, then dragging. A finger hides the place it
        /// points at, so the event starts out this many minutes long.
        case createByTouch(minutes: Int)
        /// Dragging an event, or one of its edges. The span is the event as it was.
        case move(WallSpan)
        case resizeStart(WallSpan)
        case resizeEnd(WallSpan)
    }

    static let step = 15

    var kind: Kind
    var from: GridPoint
    var to: GridPoint

    /// The span as it would be if the drag ended now.
    var span: WallSpan {
        switch kind {
        case .create: created(atLeast: Self.step)
        case .createByTouch(let minutes): created(atLeast: max(Self.step, minutes))
        case .move(let original): moved(original)
        case .resizeStart(let original): resizedStart(original)
        case .resizeEnd(let original): resizedEnd(original)
        }
    }

    /// How far the event's start and end move, in minutes, for `AppModel.shift`. Nil when
    /// nothing changes.
    var change: (start: Int, end: Int)? {
        switch kind {
        case .create, .createByTouch: nil
        case .move(let original), .resizeStart(let original), .resizeEnd(let original):
            span == original
                ? nil : (span.start - original.start, span.end - original.end)
        }
    }

    /// The start of the quarter hour a point falls in.
    static func snappedDown(_ minute: Double) -> Int {
        min(Int((minute / Double(step)).rounded(.down)) * step, WallSpan.minutesPerDay - step)
    }

    /// A new event covers every quarter hour the drag touched, on the day it began. Dragging
    /// up works too.
    private func created(atLeast minutes: Int) -> WallSpan {
        let anchor = Self.snappedDown(from.minute)
        let start = min(anchor, Self.snappedDown(to.minute))
        let reached = Int((to.minute / Double(Self.step)).rounded(.up)) * Self.step
        let midnight = WallSpan.minutes(at: from.day, minute: 0)
        return WallSpan(
            start: midnight + start, end: midnight + max(anchor + minutes, reached))
    }

    /// The whole event moves and keeps its length. Its start stays within the day it lands
    /// on. Moving straight sideways keeps a start that is off the quarter hour.
    private func moved(_ original: WallSpan) -> WallSpan {
        let day = original.startDay + from.day.distance(to: to.day)
        let minute = original.start - WallSpan.minutes(at: original.startDay, minute: 0)
        let target = shifted(minute).map { min(max($0, 0), WallSpan.minutesPerDay - Self.step) }
        let start = WallSpan.minutes(at: day, minute: target ?? minute)
        return WallSpan(start: start, end: start + original.minutes)
    }

    /// The start moves within its own day and stops a quarter hour before the end.
    private func resizedStart(_ original: WallSpan) -> WallSpan {
        let midnight = WallSpan.minutes(at: original.startDay, minute: 0)
        guard let target = shifted(original.start - midnight) else { return original }
        let latest = min(
            original.end - min(Self.step, original.minutes),
            midnight + WallSpan.minutesPerDay - Self.step)
        return WallSpan(start: max(midnight, min(midnight + target, latest)), end: original.end)
    }

    /// The end moves within the day it is drawn on, as far as midnight, and stops a quarter
    /// hour after the start.
    private func resizedEnd(_ original: WallSpan) -> WallSpan {
        let day = WallSpan.day(of: max(original.start, original.end - 1))
        let midnight = WallSpan.minutes(at: day, minute: 0)
        guard let target = shifted(original.end - midnight) else { return original }
        let earliest = original.start + min(Self.step, original.minutes)
        let end = max(midnight + min(max(target, 0), WallSpan.minutesPerDay), earliest)
        return WallSpan(start: original.start, end: end)
    }

    /// A minute after the drag's vertical distance, snapped. Nil when the distance is too
    /// small to mean anything.
    private func shifted(_ minute: Int) -> Int? {
        let distance = to.minute - from.minute
        guard abs(distance) >= Double(Self.step) / 2 else { return nil }
        return Int(((Double(minute) + distance) / Double(Self.step)).rounded()) * Self.step
    }
}

nonisolated extension TimeGridGeometry {
    /// The block under a finger, the one drawn on top when several are. Nil for empty space.
    func block(at location: CGPoint, among blocks: [OverlapLayout.Placed]) -> OverlapLayout.Placed? {
        // Frames count from the leading edge.
        let point = CGPoint(x: isRightToLeft ? width - location.x : location.x, y: location.y)
        return blocks.last { frame(of: $0).contains(point) }
    }
}

/// A drag in the all-day section, which counts whole days.
nonisolated struct DayDrag: Equatable, Sendable {
    enum Kind: Equatable, Sendable {
        /// Dragging across empty space.
        case create
        /// Dragging a chip. The days are the event's as it was.
        case move(ClosedRange<Day>)
    }

    var kind: Kind
    var from: Day
    var to: Day

    /// The days as they would be if the drag ended now.
    var days: ClosedRange<Day> {
        switch kind {
        case .create: min(from, to)...max(from, to)
        case .move(let days): days.lowerBound + offset...days.upperBound + offset
        }
    }

    /// How far the event moves, in minutes, for `AppModel.shift`. Nil when nothing changes.
    var change: (start: Int, end: Int)? {
        guard case .move = kind, offset != 0 else { return nil }
        return (offset * WallSpan.minutesPerDay, offset * WallSpan.minutesPerDay)
    }

    private var offset: Int { from.distance(to: to) }
}
