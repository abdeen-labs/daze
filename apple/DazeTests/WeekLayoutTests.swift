import Foundation
import Testing

@testable import Daze

struct WeekLayoutTests {
    let sunday = Day(year: 2027, month: 1, day: 10)

    private func bar(_ id: String, _ first: Int, _ last: Int) -> LayoutItem {
        LayoutItem(id: id, days: sunday + first...sunday + last, isBar: true, startMs: Int64(first))
    }

    private func line(_ id: String, _ day: Int, at start: Int64) -> LayoutItem {
        LayoutItem(id: id, days: sunday + day...sunday + day, isBar: false, startMs: start)
    }

    private func lanes(_ layout: WeekLayout) -> [String: Int] {
        Dictionary(uniqueKeysWithValues: layout.segments.map { ($0.id, $0.lane) })
    }

    @Test func overlappingBarsGetTheirOwnLanes() {
        let layout = WeekLayout(start: sunday, items: [bar("b", 2, 4), bar("a", 0, 3), bar("c", 5, 6)])
        #expect(lanes(layout) == ["a": 0, "b": 1, "c": 0])
    }

    @Test func nothingInALaneOverlaps() {
        var items: [LayoutItem] = []
        for index in 0..<60 {
            let first = (index * 5) % 11 - 2
            items.append(
                index % 3 == 0
                    ? bar("bar\(index)", first, first + index % 4)
                    : line("line\(index)", index % 7, at: Int64(index)))
        }
        let layout = WeekLayout(start: sunday, items: items)
        for a in layout.segments {
            for b in layout.segments where a.id < b.id && a.lane == b.lane {
                #expect(!a.columns.overlaps(b.columns))
            }
        }
    }

    @Test func orderFromTheEngineDoesNotMatter() {
        let items = [
            bar("a", 0, 3), bar("b", 0, 3), bar("c", 1, 1), line("d", 1, at: 5),
            line("e", 1, at: 5), line("f", 1, at: 2),
        ]
        let layout = WeekLayout(start: sunday, items: items)
        for offset in 1..<items.count {
            let rotated = Array(items[offset...] + items[..<offset])
            #expect(WeekLayout(start: sunday, items: rotated) == layout)
        }
        #expect(layout.occurrenceIDs(on: sunday + 1) == ["a", "b", "c", "f", "d", "e"])
    }

    @Test func addingALaterEventMovesNoBar() {
        let bars = [bar("a", 0, 6), bar("b", 1, 2), bar("c", 3, 5)]
        let before = lanes(WeekLayout(start: sunday, items: bars))
        let after = lanes(WeekLayout(start: sunday, items: bars + [line("x", 2, at: 9), bar("z", 6, 8)]))
        #expect(before.allSatisfy { after[$0.key] == $0.value })
    }

    @Test func linesFillTheGapsUnderShorterBars() {
        let layout = WeekLayout(
            start: sunday, items: [bar("a", 0, 1), bar("b", 1, 3), line("x", 2, at: 1), line("y", 2, at: 2)])
        #expect(lanes(layout) == ["a": 0, "b": 1, "x": 0, "y": 2])
    }

    @Test func barsContinueAcrossWeeks() {
        let long = bar("trip", 5, 15)  // Friday to the Monday after next.
        let weeks = [0, 7, 14].map { WeekLayout(start: sunday + $0, items: [long]).segments }
        #expect(weeks.map { $0.map(\.columns) } == [[5...6], [0...6], [0...1]])
        #expect(weeks.map { $0[0].continuesBefore } == [false, true, true])
        #expect(weeks.map { $0[0].continuesAfter } == [true, true, false])
        #expect(WeekLayout(start: sunday + 21, items: [long]).segments.isEmpty)
    }

    @Test func aBarFromLastWeekStaysOnTop() {
        let layout = WeekLayout(start: sunday, items: [bar("new", 0, 6), bar("old", -3, 1)])
        #expect(lanes(layout) == ["old": 0, "new": 1])
    }

    @Test func barsCrossAMonthBoundaryInBothMonths() {
        let context = DateContext.test()
        let first = Day(year: 2027, month: 3, day: 30)
        let item = LayoutItem(id: "x", days: first...first + 4, isBar: true, startMs: 0)
        for month in [3, 4] {
            let grid = MonthGrid(containing: Day(year: 2027, month: month, day: 15), in: context)
            let segments = grid.weekStarts.flatMap { WeekLayout(start: $0, items: [item]).segments }
            #expect(segments.map(\.columns) == [2...6])
        }
    }

    // MARK: What fits

    @Test func everythingShowsWhenItFits() {
        let items = (0..<4).map { line("\($0)", 3, at: Int64($0)) }
        let fitted = WeekLayout(start: sunday, items: items).fitted(lines: 4)
        #expect(fitted.segments.count == 4)
        #expect(fitted.hiddenCounts == [0, 0, 0, 0, 0, 0, 0])
    }

    @Test func aFullDayGivesUpALineForTheCount() {
        let items = (0..<5).map { line("\($0)", 3, at: Int64($0)) }
        let fitted = WeekLayout(start: sunday, items: items).fitted(lines: 4)
        #expect(fitted.segments.map(\.id) == ["0", "1", "2"])
        #expect(fitted.hiddenCounts == [0, 0, 0, 2, 0, 0, 0])
    }

    @Test func aBarThatLosesItsPlaceIsCountedOnEveryDay() {
        // The bar sits on the last line, which day 3 needs for its count.
        let items = [bar("a", 2, 3), bar("b", 2, 4)] + (0..<3).map { line("\($0)", 3, at: Int64($0)) }
        let fitted = WeekLayout(start: sunday, items: items).fitted(lines: 2)
        #expect(fitted.segments.map(\.id) == ["b"])
        #expect(fitted.hiddenCounts == [0, 0, 1, 4, 0, 0, 0])
    }

    @Test(arguments: 1...6) func countsAlwaysAddUp(lines: Int) {
        let items =
            (0..<9).map { bar("b\($0)", $0 % 5, $0 % 5 + $0 % 3) }
            + (0..<20).map { line("l\($0)", $0 % 7, at: Int64($0)) }
        let layout = WeekLayout(start: sunday, items: items)
        let fitted = layout.fitted(lines: lines)
        for column in 0..<7 {
            let shown = fitted.segments.filter { $0.columns.contains(column) }
            let hidden = fitted.hiddenCounts[column]
            #expect(shown.count + hidden == layout.occurrenceIDs(on: sunday + column).count)
            // Nothing may sit on the line that says how many are hidden.
            #expect(shown.allSatisfy { $0.lane < (hidden > 0 ? lines - 1 : lines) })
        }
    }

    @Test func aFewHundredEventsLayOutQuickly() {
        let items = (0..<500).map { index in
            index % 5 == 0
                ? bar("\(index)", index % 40, index % 40 + index % 6)
                : line("\(index)", index % 42, at: Int64(index))
        }
        let elapsed = ContinuousClock().measure {
            for week in 0..<6 {
                _ = WeekLayout(start: sunday + week * 7, items: items).fitted(lines: 5)
            }
        }
        #expect(elapsed < .milliseconds(100))
    }

    @Test func aRowOfOneDayHidesWhatDoesNotFit() {
        let items = [bar("a", -1, 2), bar("b", 0, 0), bar("c", 0, 3), bar("next", 1, 1)]
        let layout = WeekLayout(start: sunday, dayCount: 1, items: items)
        #expect(lanes(layout) == ["a": 0, "c": 1, "b": 2])
        #expect(layout.laneCount == 3)
        #expect(layout.segments[0].continuesBefore && layout.segments[0].continuesAfter)
        let fitted = layout.fitted(lines: 2)
        #expect(fitted.segments.map(\.id) == ["a"])
        #expect(fitted.hiddenCounts == [2])
    }

    @Test func allDayLanesAreReusedOnceFree() {
        let items = [bar("trip", 0, 2), bar("visit", 1, 4), bar("fair", 3, 5), bar("game", 5, 5)]
        let layout = WeekLayout(start: sunday, items: items)
        #expect(lanes(layout) == ["trip": 0, "visit": 1, "fair": 0, "game": 1])
        #expect(layout.laneCount == 2)
        // Where a new event would go.
        #expect(layout.freeLane(in: 6...6) == 0)
        #expect(layout.freeLane(in: 0...0) == 1)
        #expect(layout.freeLane(in: 0...4) == 2)
    }
}
