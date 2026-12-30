import CoreGraphics

/// How the width of a calendar is shared among its days. One of them, today in a week, can be wider
/// than the rest.
nonisolated struct DayColumns: Equatable, Sendable {
    var count: Int
    /// The wide one, counted from 0.
    var wide: Int?
    /// How wide the last column is when only the beginning of that day shows. The others share the
    /// rest.
    var peek: CGFloat?

    /// The leading edge of a column on a whole point, which keeps edges sharp and columns aligned
    /// from row to row. `index` can be `count`.
    func edge(_ index: Int, in width: CGFloat) -> CGFloat {
        guard let peek, count > 1 else {
            return (width * share(before: index) / share(before: count)).rounded()
        }
        if index == count { return width.rounded() }
        return (max(0, width - peek) * share(before: index) / share(before: count - 1)).rounded()
    }

    /// The column under a point. Points outside count as the nearest one.
    func index(at x: CGFloat, in width: CGFloat) -> Int {
        (0..<count).last { edge($0, in: width) <= x } ?? 0
    }

    private func share(before index: Int) -> CGFloat {
        let extra = wide.map { $0 < index } == true ? Theme.Grid.todayWidth - 1 : 0
        return CGFloat(index) + extra
    }
}
