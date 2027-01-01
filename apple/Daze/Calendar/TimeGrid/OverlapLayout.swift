/// Resolves horizontal column placement for overlapping events within a day.
nonisolated enum OverlapLayout {
    struct Placed: Equatable, Identifiable, Sendable {
        let piece: WallSpan.Piece
        /// Zero-based leading column index.
        let column: Int
        /// Number of columns spanned by this block.
        let width: Int
        /// Total columns in this block's overlap cluster.
        let columnCount: Int

        /// Stable identifier unique across visible days.
        var id: String { "\(piece.occurrenceID)@\(piece.day.number)" }

        /// Creates a full-width placement for a non-overlapping piece.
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

    /// Rendered minute range for a piece, expanded to `minimum` duration and clamped within the
    /// day.
    static func drawnMinutes(of piece: WallSpan.Piece, minimum: Int) -> Range<Int> {
        let length = max(piece.end - piece.start, minimum)
        let start = max(0, min(piece.start, WallSpan.minutesPerDay - length))
        return start..<start + length
    }

    /// Overflow group represented by a "+N more" block in the final column.
    struct More: Equatable, Identifiable, Sendable {
        /// Grid placement for the overflow block; its synthetic piece spans all hidden items.
        let placed: Placed
        /// Hidden occurrence IDs sorted by start time.
        let hidden: [String]

        var id: String { placed.id }
    }

    struct Arrangement: Equatable, Sendable {
        var shown: [Placed] = []
        var more: [More] = []
    }

    /// Computes column placements for a single day's pieces. Connected overlapping items form a
    /// cluster; each item takes the first available column and expands into adjacent free columns.
    /// Non-overlapping items span the full width.
    ///
    /// `minimum` sets the minimum rendered duration in minutes so visually touching short blocks
    /// are treated as overlapping.
    ///
    /// Each cluster is capped at `max(most, 2)` columns. Excess overlapping items in or beyond the
    /// final column collapse into a "+N more" block, except for the item matching `kept`.
    static func place(
        _ pieces: [WallSpan.Piece], minimum: Int, most: Int = .max, keeping kept: String? = nil
    ) -> Arrangement {
        let items = pieces.map { Item(piece: $0, range: drawnMinutes(of: $0, minimum: minimum)) }
            .sorted { a, b in
                // Sort by start time ascending, then end time descending, then ID for determinism.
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

    /// Partitions sorted items into connected overlap clusters.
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

    /// Places a single overlap cluster. When `kept` is specified, reserves the penultimate column
    /// for it before placing other items so earlier columns do not shift.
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

        // Keep items in the final column visible unless another item overlaps them past the column cap.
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
