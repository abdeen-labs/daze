/// Shares a day's width between events that overlap.
nonisolated enum OverlapLayout {
    struct Placed: Equatable, Identifiable, Sendable {
        let piece: WallSpan.Piece
        /// Counted from 0 at the leading edge.
        let column: Int
        /// How many columns wide the block is.
        let width: Int
        /// How many columns the block's group of overlapping events has.
        let columnCount: Int

        /// Unique among all blocks on screen.
        var id: String { "\(piece.occurrenceID)@\(piece.day.number)" }

        /// A piece that has its day to itself.
        init(alone piece: WallSpan.Piece) {
            self.init(piece: piece, column: 0, width: 1, columnCount: 1)
        }

        init(piece: WallSpan.Piece, column: Int, width: Int, columnCount: Int) {
            self.piece = piece
            self.column = column
            self.width = width
            self.columnCount = columnCount
        }
    }

    /// The minutes a block takes up as drawn. A short one is drawn taller than it lasts, and
    /// moves up when it would run past the end of the day.
    static func drawnMinutes(of piece: WallSpan.Piece, minimum: Int) -> Range<Int> {
        let length = max(piece.end - piece.start, minimum)
        let start = max(0, min(piece.start, WallSpan.minutesPerDay - length))
        return start..<start + length
    }

    /// Places one day's pieces. Events that overlap, directly or through others, form a
    /// group. Each takes the first free column of its group and widens over the columns
    /// beside it that stay free. An event that overlaps nothing gets the full width.
    ///
    /// `minimum` is the fewest minutes a block is drawn with, so that short events that
    /// would touch on screen count as overlapping.
    static func place(_ pieces: [WallSpan.Piece], minimum: Int) -> [Placed] {
        struct Item {
            let piece: WallSpan.Piece
            let range: Range<Int>
            var column = 0
        }
        let items = pieces.map { Item(piece: $0, range: drawnMinutes(of: $0, minimum: minimum)) }
            .sorted { a, b in
                // The longer of two that start together goes first; the ID settles ties.
                if a.range.lowerBound != b.range.lowerBound {
                    return a.range.lowerBound < b.range.lowerBound
                }
                if a.range.upperBound != b.range.upperBound {
                    return a.range.upperBound > b.range.upperBound
                }
                return a.piece.occurrenceID < b.piece.occurrenceID
            }

        var placed: [Placed] = []
        var group: [Item] = []
        var groupEnd = 0
        /// When each of the group's columns is free again.
        var columnEnds: [Int] = []

        func closeGroup() {
            for item in group {
                let next =
                    group.filter { $0.column > item.column && $0.range.overlaps(item.range) }
                    .map(\.column).min() ?? columnEnds.count
                placed.append(
                    Placed(
                        piece: item.piece, column: item.column, width: next - item.column,
                        columnCount: columnEnds.count))
            }
            group = []
            columnEnds = []
        }

        for var item in items {
            if item.range.lowerBound >= groupEnd { closeGroup() }
            item.column =
                columnEnds.firstIndex { $0 <= item.range.lowerBound } ?? columnEnds.count
            if item.column == columnEnds.count { columnEnds.append(0) }
            columnEnds[item.column] = item.range.upperBound
            group.append(item)
            groupEnd = max(groupEnd, item.range.upperBound)
        }
        closeGroup()
        return placed
    }
}
