import CoreGraphics

/// Divides horizontal width across day columns, optionally widening one column (today in week view).
nonisolated struct DayColumns: Equatable, Sendable {
    var count: Int
    /// Zero-based index of the widened column, if any.
    var wide: Int?

    /// Leading x-coordinate of `index` (rounded to whole points for crisp edges and row alignment).
    /// `index` may equal `count`.
    func edge(_ index: Int, in width: CGFloat) -> CGFloat {
        (width * share(before: index) / share(before: count)).rounded()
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
