import CoreGraphics

/// Divides horizontal width across day columns, optionally widening one column (today in week view)
/// or reserving a trailing peek column.
nonisolated struct DayColumns: Equatable, Sendable {
    var count: Int
    /// Zero-based index of the widened column, if any.
    var wide: Int?
    /// Fixed width for the trailing peek column; remaining columns divide the rest.
    var peek: CGFloat?

    /// Leading x-coordinate of `index` (rounded to whole points for crisp edges and row alignment).
    /// `index` may equal `count`.
    func edge(_ index: Int, in width: CGFloat) -> CGFloat {
        guard let peek, count > 1 else {
            return (width * share(before: index) / share(before: count)).rounded()
        }
        if index == count { return width.rounded() }
        return (max(0, width - peek) * share(before: index) / share(before: count - 1)).rounded()
    }

    /// Column index containing `x`, clamped to valid bounds.
    func index(at x: CGFloat, in width: CGFloat) -> Int {
        (0..<count).last { edge($0, in: width) <= x } ?? 0
    }

    private func share(before index: Int) -> CGFloat {
        let extra = wide.map { $0 < index } == true ? Theme.Grid.todayWidth - 1 : 0
        return CGFloat(index) + extra
    }
}
