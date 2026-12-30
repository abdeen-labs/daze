import CoreGraphics
import Foundation

/// A place in the time grid, before any snapping.
nonisolated struct GridPoint: Equatable, Sendable {
    var day: Day
    /// Minutes after midnight, 0 to 1440.
    var minute: Double
}

/// The arithmetic between points on screen and days and minutes. The origin is the top left
/// corner of the day columns, without the hour labels.
nonisolated struct TimeGridGeometry: Equatable, Sendable {
    var days: Range<Day>
    var width: CGFloat
    var hourHeight: CGFloat
    var isRightToLeft = false
    /// The day that gets a wider column, if it is one of `days`.
    var wideDay: Day?
    /// How much shows of the last day; see `DayColumns.peek`.
    var peek: CGFloat?

    /// The shortest a block is drawn: one line of text.
    static let minimumBlockHeight: CGFloat = 20

    var dayCount: Int { days.lowerBound.distance(to: days.upperBound) }

    /// The minutes a block of the minimum height covers.
    static func minimumMinutes(hourHeight: CGFloat) -> Int {
        Int((minimumBlockHeight / hourHeight * 60).rounded(.up))
    }

    var columns: DayColumns {
        let wide = wideDay.flatMap { days.contains($0) ? days.lowerBound.distance(to: $0) : nil }
        return DayColumns(count: dayCount, wide: dayCount > 1 ? wide : nil, peek: peek)
    }

    /// The leading edge of a day's column, on a whole point. `index` can be `dayCount`.
    func edge(_ index: Int) -> CGFloat { columns.edge(index, in: width) }

    func y(minute: Int) -> CGFloat {
        CGFloat(minute) / 60 * hourHeight
    }

    /// The day and minute under a point. Points outside the grid count as its nearest edge.
    func point(at location: CGPoint) -> GridPoint {
        let minute = Double(location.y / hourHeight * 60)
        return GridPoint(day: day(atX: location.x), minute: min(max(minute, 0), 1440))
    }

    func day(atX x: CGFloat) -> Day {
        let x = isRightToLeft ? width - x : x
        return days.lowerBound + columns.index(at: x, in: width)
    }

    /// Where a block goes, from the leading edge. It leaves a strip free at the end of its
    /// day, so there is always some empty space to click.
    func frame(of placed: OverlapLayout.Placed) -> CGRect {
        let index = days.lowerBound.distance(to: placed.piece.day)
        let margin = Theme.Grid.gap / 2
        let left = edge(index) + margin + 4
        let column = max(0, edge(index + 1) - margin - 8 - left) / CGFloat(placed.columnCount)
        let minutes = OverlapLayout.drawnMinutes(
            of: placed.piece, minimum: Self.minimumMinutes(hourHeight: hourHeight))
        let isLast = placed.column + placed.width >= placed.columnCount
        // The small gaps keep blocks that touch in time apart on screen.
        return CGRect(
            x: left + column * CGFloat(placed.column), y: y(minute: minutes.lowerBound) + 1,
            width: max(0, column * CGFloat(placed.width) - (isLast ? 0 : 3)),
            height: blockHeight(of: placed.piece))
    }

    func blockHeight(of piece: WallSpan.Piece) -> CGFloat {
        let minutes = OverlapLayout.drawnMinutes(
            of: piece, minimum: Self.minimumMinutes(hourHeight: hourHeight))
        return y(minute: minutes.count) - 2
    }

    // MARK: Scrolling

    /// The minute to put at the top when the grid opens: a little before now when today is
    /// on screen, otherwise a little before the working day.
    static func openingMinute(now: Int?) -> Int {
        now.map { max(0, $0 - 120) } ?? 7 * 60 + 30
    }

    /// How far to scroll so that `target` shows, or nil when it already does.
    static func offset(showing target: Range<CGFloat>, in visible: Range<CGFloat>) -> CGFloat? {
        let margin: CGFloat = 12
        if target.lowerBound < visible.lowerBound { return max(0, target.lowerBound - margin) }
        guard target.upperBound > visible.upperBound else { return nil }
        // A block taller than the window shows from its top.
        let height = visible.upperBound - visible.lowerBound
        return max(0, min(target.lowerBound - margin, target.upperBound + margin - height))
    }
}
