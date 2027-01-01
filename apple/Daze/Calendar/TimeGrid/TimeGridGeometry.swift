import CoreGraphics
import Foundation

/// Unsnapped day and minute coordinate in the time grid.
nonisolated struct GridPoint: Equatable, Sendable {
    var day: Day
    /// Minutes after midnight, 0 to 1440.
    var minute: Double
}

/// Coordinate conversions between screen points and day/minute positions. Origin is the top-left
/// of the day columns (excluding hour labels).
nonisolated struct TimeGridGeometry: Equatable, Sendable {
    var days: Range<Day>
    var width: CGFloat
    var hourHeight: CGFloat
    var isRightToLeft = false
    /// Day receiving a wider column when present in `days`.
    var wideDay: Day?
    var density = GridDensity.regular

    /// Minimum rendered block height (one line of text).
    static let minimumBlockHeight: CGFloat = 20

    var dayCount: Int { days.lowerBound.distance(to: days.upperBound) }

    /// Duration in minutes corresponding to `minimumBlockHeight`.
    static func minimumMinutes(hourHeight: CGFloat) -> Int {
        Int((minimumBlockHeight / hourHeight * 60).rounded(.up))
    }

    var columns: DayColumns {
        let wide = wideDay.flatMap { days.contains($0) ? days.lowerBound.distance(to: $0) : nil }
        return DayColumns(count: dayCount, wide: dayCount > 1 ? wide : nil)
    }

    /// Leading x-coordinate of column `index` (rounded to whole points); `index` may equal `dayCount`.
    func edge(_ index: Int) -> CGFloat { columns.edge(index, in: width) }

    func y(minute: Int) -> CGFloat {
        CGFloat(minute) / 60 * hourHeight
    }

    /// Converts a point to a `GridPoint`, clamping outside coordinates to grid bounds.
    func point(at location: CGPoint) -> GridPoint {
        let minute = Double(location.y / hourHeight * 60)
        return GridPoint(day: day(atX: location.x), minute: min(max(minute, 0), 1440))
    }

    func day(atX x: CGFloat) -> Day {
        let x = isRightToLeft ? width - x : x
        return days.lowerBound + columns.index(at: x, in: width)
    }

    /// Usable horizontal range for events inside `day`, excluding gaps and insets.
    private func room(on day: Day) -> Range<CGFloat> {
        let index = days.lowerBound.distance(to: day)
        let left = edge(index) + density.gap / 2 + density.leadingInset
        return left..<max(left, edge(index + 1) - density.gap / 2 - density.trailingInset)
    }

    /// Maximum number of side-by-side event columns that fit on `day`.
    func mostColumns(on day: Day) -> Int {
        let room = room(on: day)
        return max(2, Int((room.upperBound - room.lowerBound) / density.leastBlockWidth))
    }

    /// Horizontal origin and width for an item occupying `width` columns starting at `column` out
    /// of `columnCount`.
    func span(on day: Day, column: Int, width: Int, columnCount: Int) -> (x: CGFloat, width: CGFloat) {
        let room = room(on: day)
        let share = (room.upperBound - room.lowerBound) / CGFloat(columnCount)
        let isLast = column + width >= columnCount
        return (
            room.lowerBound + share * CGFloat(column),
            max(0, share * CGFloat(width) - (isLast ? 0 : density.blockGap))
        )
    }

    /// Computes a block's frame.
    func frame(of placed: OverlapLayout.Placed) -> CGRect {
        let across = span(
            on: placed.piece.day, column: placed.column, width: placed.width,
            columnCount: placed.columnCount)
        let minutes = OverlapLayout.drawnMinutes(
            of: placed.piece, minimum: Self.minimumMinutes(hourHeight: hourHeight))
        // Inset vertically by 1 pt on each side to visually separate adjacent blocks.
        return CGRect(
            x: across.x, y: y(minute: minutes.lowerBound) + 1, width: across.width,
            height: blockHeight(of: placed.piece))
    }

    func blockHeight(of piece: WallSpan.Piece) -> CGFloat {
        let minutes = OverlapLayout.drawnMinutes(
            of: piece, minimum: Self.minimumMinutes(hourHeight: hourHeight))
        return y(minute: minutes.count) - 2
    }

    // MARK: Scrolling

    /// Default initial scroll minute: 2 hours before `now` when today is visible, otherwise 7:30 AM.
    static func openingMinute(now: Int?) -> Int {
        now.map { max(0, $0 - 120) } ?? 7 * 60 + 30
    }

    /// Target scroll y-offset to reveal `target` within `visible`, or nil if already visible.
    static func offset(showing target: Range<CGFloat>, in visible: Range<CGFloat>) -> CGFloat? {
        let margin: CGFloat = 12
        if target.lowerBound < visible.lowerBound { return max(0, target.lowerBound - margin) }
        guard target.upperBound > visible.upperBound else { return nil }
        // Align blocks taller than the viewport to their top edge.
        let height = visible.upperBound - visible.lowerBound
        return max(0, min(target.lowerBound - margin, target.upperBound + margin - height))
    }
}
