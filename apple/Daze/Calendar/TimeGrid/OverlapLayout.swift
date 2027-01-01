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

    /// Events that do not fit beside the others, behind one "+N more" block in the last column.
    struct More: Equatable, Identifiable, Sendable {
        /// The block's place. Its piece spans everything hidden and names no event.
        let placed: Placed
        /// IDs of the hidden events, by start time.
        let hidden: [String]

        var id: String { placed.id }
    }

    struct Arrangement: Equatable, Sendable {
        var shown: [Placed] = []
        var more: [More] = []
    }

    /// Places one day's pieces. Events that overlap, directly or through others, form a
    /// group. Each takes the first free column of its group and widens over the columns
    /// beside it that stay free. An event that overlaps nothing gets the full width.
    ///
    /// `minimum` is the fewest minutes a block is drawn with, so that short events that
    /// would touch on screen count as overlapping.
    ///
    /// A group has at most `most` columns, never fewer than two. Where more events overlap than
    /// that, the ones that would be in the last column or past it go behind a "+N more" block,
    /// but never the event called `kept`.
    static func place(
        _ pieces: [WallSpan.Piece], minimum: Int, most: Int = .max, keeping kept: String? = nil
    ) -> Arrangement {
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
        var arrangement = Arrangement()
        for group in groups(of: items) {
            var own = arrange(group, most: max(most, 2))
            if let kept, own.more.contains(where: { $0.hidden.contains(kept) }) {
                own = arrange(group, most: max(most, 2), keeping: kept)
            }
            arrangement.shown += own.shown
            arrangement.more += own.more
        }
        return arrangement
    }

    private struct Item {
        let piece: WallSpan.Piece
        let range: Range<Int>
        var column = 0
    }

    /// Splits sorted items where nothing overlaps.
    private static func groups(of items: [Item]) -> [[Item]] {
        var groups: [[Item]] = []
        var end = Int.min
        for item in items {
            if item.range.lowerBound >= end || groups.isEmpty { groups.append([]) }
            groups[groups.count - 1].append(item)
            end = max(end, item.range.upperBound)
        }
        return groups
    }

    /// Places one group. The event called `kept` takes the last column before "+N more" ahead of
    /// the others, so that the columns before it stay as they are.
    private static func arrange(
        _ group: [Item], most: Int, keeping kept: String? = nil
    ) -> Arrangement {
        var items: [Item] = []
        var columns: [[Range<Int>]] = []
        if var item = group.first(where: { $0.piece.occurrenceID == kept }) {
            item.column = most - 2
            columns = Array(repeating: [], count: most - 1)
            columns[item.column].append(item.range)
            items.append(item)
        }
        for var item in group where item.piece.occurrenceID != kept {
            item.column =
                columns.firstIndex { !$0.contains { $0.overlaps(item.range) } } ?? columns.count
            if item.column == columns.count { columns.append([]) }
            columns[item.column].append(item.range)
            items.append(item)
        }

        // Events in the last column stay where nothing else would need a column past it.
        let last = min(columns.count, most) - 1
        var more: [(range: Range<Int>, hidden: [String])] = []
        if columns.count > most {
            let crowd = items.filter { $0.column >= last }
                .sorted { $0.range.lowerBound < $1.range.lowerBound }
            let crowds = groups(of: crowd).filter { $0.count > 1 }
            let hidden = Set(crowds.joined().map(\.piece.occurrenceID))
            items.removeAll { hidden.contains($0.piece.occurrenceID) }
            more = crowds.map { crowd in
                let end = crowd.map(\.range.upperBound).max() ?? 0
                return (crowd[0].range.lowerBound..<end, crowd.map(\.piece.occurrenceID))
            }
        }

        let shown = items.map { item in
            let next =
                items.filter { $0.column > item.column && $0.range.overlaps(item.range) }
                .map(\.column).min()
                ?? (more.contains { $0.range.overlaps(item.range) } ? last : last + 1)
            return Placed(
                piece: item.piece, column: item.column, width: next - item.column,
                columnCount: last + 1)
        }
        let day = group[0].piece.day
        return Arrangement(
            shown: shown,
            more: more.map { range, hidden in
                let piece = WallSpan.Piece(
                    occurrenceID: "more/\(range.lowerBound)", day: day, start: range.lowerBound,
                    end: range.upperBound, continuesBefore: false, continuesAfter: false)
                return More(
                    placed: Placed(piece: piece, column: last, width: 1, columnCount: last + 1),
                    hidden: hidden)
            })
    }
}
