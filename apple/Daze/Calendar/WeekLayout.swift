import DazeFFI

/// One occurrence as the layout sees it: which days it covers and how it is drawn.
nonisolated struct LayoutItem: Equatable, Sendable {
    let id: String
    let days: ClosedRange<Day>
    /// Drawn as a bar across its days rather than as a line of text on its first day.
    let isBar: Bool
    let startMs: Int64

    init(id: String, days: ClosedRange<Day>, isBar: Bool, startMs: Int64) {
        self.id = id
        self.days = days
        self.isBar = isBar
        self.startMs = startMs
    }

    /// All-day events and events of a day or longer are bars. A shorter event that runs past
    /// midnight, such as a late party, stays a line on the day it starts.
    init(_ occurrence: OccurrenceView, in context: DateContext) {
        let days = occurrence.days(in: context)
        let isBar =
            occurrence.allDay != nil || occurrence.endMs - occurrence.startMs >= 24 * 3_600_000
        self.init(
            id: occurrence.id, days: isBar ? days : days.lowerBound...days.lowerBound,
            isBar: isBar, startMs: occurrence.startMs)
    }

    /// Bars first, then lines. Among bars, the earlier start and then the longer one goes on
    /// top, so a bar that carries over from last week stays above ones that start this week.
    /// The ID settles ties, so the order never depends on how the engine listed them.
    static func precedes(_ a: LayoutItem, _ b: LayoutItem) -> Bool {
        if a.isBar != b.isBar { return a.isBar }
        if a.isBar {
            if a.days.lowerBound != b.days.lowerBound {
                return a.days.lowerBound < b.days.lowerBound
            }
            if a.days.upperBound != b.days.upperBound {
                return a.days.upperBound > b.days.upperBound
            }
        }
        return a.startMs != b.startMs ? a.startMs < b.startMs : a.id < b.id
    }
}

/// Where each occurrence goes in a row of days, usually a week: its columns, and a lane
/// (line) that it keeps on every day of the row.
nonisolated struct WeekLayout: Equatable, Sendable {
    struct Segment: Equatable, Identifiable, Sendable {
        /// The occurrence's ID. An occurrence has at most one segment per week.
        let id: String
        /// Counted from 0, the row's first day.
        let columns: ClosedRange<Int>
        let lane: Int
        let isBar: Bool
        /// The bar carries on from the week before, or into the week after.
        let continuesBefore: Bool
        let continuesAfter: Bool
    }

    let start: Day
    let dayCount: Int
    /// In lane order.
    let segments: [Segment]

    var days: Range<Day> { start..<start + dayCount }

    /// `dayCount` can be 1 to 31.
    init(start: Day, dayCount: Int = 7, items: [LayoutItem]) {
        self.start = start
        self.dayCount = dayCount
        let week = start...(start + dayCount - 1)
        // For each lane, the columns already taken, as bits.
        var lanes: [UInt32] = []
        var segments: [Segment] = []

        for item in items.filter({ $0.days.overlaps(week) }).sorted(by: LayoutItem.precedes) {
            let shown = item.days.clamped(to: week)
            let columns =
                start.distance(to: shown.lowerBound)...start.distance(to: shown.upperBound)
            let bits = columns.reduce(into: UInt32(0)) { $0 |= 1 << $1 }

            let lane = lanes.firstIndex { $0 & bits == 0 } ?? lanes.count
            if lane == lanes.count { lanes.append(0) }
            lanes[lane] |= bits

            segments.append(
                Segment(
                    id: item.id, columns: columns, lane: lane, isBar: item.isBar,
                    continuesBefore: item.days.lowerBound < week.lowerBound,
                    continuesAfter: item.days.upperBound > week.upperBound))
        }
        self.segments = segments.sorted {
            ($0.lane, $0.columns.lowerBound) < ($1.lane, $1.columns.lowerBound)
        }
    }

    /// What fits when each day has room for `lines` lines.
    struct Fitted: Equatable, Sendable {
        var segments: [Segment]
        /// How many occurrences each day leaves out. A day that leaves any out
        /// gives up its last line to say so.
        var hiddenCounts: [Int]
    }

    func fitted(lines: Int) -> Fitted {
        let lines = max(lines, 1)
        var limits = Array(repeating: lines, count: dayCount)
        while true {
            let shown = segments.filter { segment in
                segment.columns.allSatisfy { segment.lane < limits[$0] }
            }
            let shownIDs = Set(shown.map(\.id))
            var hidden = Array(repeating: 0, count: dayCount)
            for segment in segments where !shownIDs.contains(segment.id) {
                for column in segment.columns { hidden[column] += 1 }
            }
            // Making room for "+N more" can push out a bar, which can leave another day short,
            // so repeat until nothing changes. Limits only go down, so this ends.
            let next = hidden.map { $0 > 0 ? lines - 1 : lines }
            if next == limits { return Fitted(segments: shown, hiddenCounts: hidden) }
            limits = next
        }
    }

    /// How many lanes it takes to show everything.
    var laneCount: Int { (segments.map(\.lane).max() ?? -1) + 1 }

    /// The first lane with nothing in any of the columns.
    func freeLane(in columns: ClosedRange<Int>) -> Int {
        let taken = Set(segments.filter { $0.columns.overlaps(columns) }.map(\.lane))
        return (0...laneCount).first { !taken.contains($0) } ?? laneCount
    }

    /// Everything on a day, hidden or not, in lane order.
    func occurrenceIDs(on day: Day) -> [String] {
        let column = start.distance(to: day)
        return segments.filter { $0.columns.contains(column) }.map(\.id)
    }
}
