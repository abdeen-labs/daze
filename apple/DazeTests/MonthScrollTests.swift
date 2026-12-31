import SwiftUI
import Testing

@testable import Daze

struct MonthScrollTests {
    @Test(arguments: 1...7)
    func anOpenedMonthShowsWhollyAndIsTheOneTheViewIsAbout(firstWeekday: Int) {
        let context = DateContext.test(firstWeekday: firstWeekday)
        for offset in 0..<48 {
            let first = Day(year: 2026, month: 1, day: 1).adding(months: offset)
            let top = MonthScroll.top(for: first + 20, in: context)
            let shown = MonthScroll.visibleDays(from: top)
            #expect(top.weekday == firstWeekday)
            #expect(shown.contains(first) && shown.contains(first.adding(months: 1) - 1))
            #expect(MonthScroll.month(at: top) == first)
        }
    }

    @Test func theFocusIsOnScreenInTheMonthTheViewIsAbout() {
        let today = Day(year: 2027, month: 1, day: 13)
        let start = MonthScroll.top(for: today, in: .test())
        for week in -60...60 {
            let top = start + 7 * week
            let focus = MonthScroll.focus(at: top, today: today)
            #expect(MonthScroll.visibleDays(from: top).contains(focus))
            #expect(focus.firstOfMonth == MonthScroll.month(at: top))
        }
        #expect(MonthScroll.focus(at: start, today: today) == today)
    }

    @Test func aDayZoomsFromItsCellAndAWeekFromItsRow() {
        let top = Day(year: 2027, month: 1, day: 3)
        #expect(
            MonthScroll.center(of: top + 17, inWeekOf: top + 17, from: top)
                == UnitPoint(x: 0.5, y: 2.5 / 6))
        #expect(MonthScroll.center(of: top, inWeekOf: top, from: top) == UnitPoint(x: 0.5 / 7, y: 0.5 / 6))
        #expect(
            MonthScroll.center(of: nil, inWeekOf: top, from: top) == UnitPoint(x: 0.5, y: 0.5 / 6))
        // A day that is off screen zooms from the nearest edge.
        #expect(MonthScroll.center(of: top + 300, inWeekOf: top + 300, from: top).y == 5.5 / 6)
    }

    @Test func scrollPositionsAndWeeksMatch() {
        let week = Day(year: 2027, month: 1, day: 10)
        let column = WeekColumn(around: week)
        for offset in [-300, -1, 0, 1, 300] {
            let other = week + 7 * offset
            let y = column.offset(of: other, rowHeight: 93.5)
            #expect(column.week(at: y, rowHeight: 93.5) == other)
            #expect(column.week(at: y + 40, rowHeight: 93.5) == other)
            #expect(column.week(at: y + 50, rowHeight: 93.5) == other + 7)
        }
        #expect(column.week(at: -500, rowHeight: 93.5) == column.first)
        #expect(!column.hasRoom(around: column.first))
        #expect(column.hasRoom(around: week))
    }
}
