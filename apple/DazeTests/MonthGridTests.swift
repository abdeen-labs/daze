import Foundation
import Testing

@testable import Daze

struct MonthGridTests {
    /// Months of 2027 and 2026 that start on each weekday, Sunday first.
    @Test(arguments: [
        (2026, 2, 1), (2027, 2, 2), (2027, 6, 3), (2027, 9, 4), (2027, 4, 5), (2027, 1, 6),
        (2027, 5, 7),
    ])
    func startsOnEachWeekday(year: Int, month: Int, weekday: Int) {
        let first = Day(year: year, month: month, day: 1)
        #expect(first.weekday == weekday)
        for firstWeekday in 1...7 {
            let grid = MonthGrid(containing: first + 12, in: .test(firstWeekday: firstWeekday))
            #expect(grid.month.lowerBound == first)
            #expect(grid.weekStarts.allSatisfy { $0.weekday == firstWeekday })
            // Whole weeks that cover the month with none to spare.
            #expect(grid.days.contains(first) && grid.days.contains(grid.month.upperBound - 1))
            #expect(grid.weekStarts[0] + 7 > first)
            #expect(grid.weekStarts.last! < grid.month.upperBound)
        }
    }

    @Test func usesAsManyRowsAsNeeded() {
        let sunday = DateContext.test(firstWeekday: 1)
        let monday = DateContext.test(firstWeekday: 2)
        func rows(_ year: Int, _ month: Int, _ context: DateContext) -> Int {
            MonthGrid(containing: Day(year: year, month: month, day: 1), in: context).weekStarts.count
        }
        #expect(rows(2026, 2, sunday) == 4)
        #expect(rows(2026, 2, monday) == 5)
        #expect(rows(2027, 1, sunday) == 6)
        #expect(rows(2027, 1, monday) == 5)
    }

    @Test func dayArithmetic() {
        #expect(Day(year: 1970, month: 1, day: 1).number == 0)
        #expect(Day(year: 1969, month: 12, day: 28).weekday == 1)
        #expect(Day(year: 2028, month: 2, day: 28) + 1 == Day(year: 2028, month: 2, day: 29))
        #expect(
            Day(year: 2027, month: 1, day: 31).adding(months: 1)
                == Day(year: 2027, month: 2, day: 28))
        #expect(
            Day(year: 2027, month: 1, day: 5).adding(months: -1)
                == Day(year: 2026, month: 12, day: 5))
        let day = Day(year: 2027, month: 3, day: 9)
        #expect(Day(day.localDate) == day)
    }

    @Test func daylightSavingWeekKeepsItsDays() {
        let context = DateContext.test()
        let start = Day(year: 2027, month: 3, day: 14)  // Clocks go forward at 2:00.
        let hour: Int64 = 3_600_000
        let short = context.instants(in: start..<start + 1)
        #expect(short.upperBound - short.lowerBound == 23 * hour)
        let week = context.instants(in: start..<start + 7)
        #expect(week.upperBound - week.lowerBound == (7 * 24 - 1) * hour)
        for day in start..<start + 7 {
            let instants = context.instants(in: day..<day + 1)
            #expect(context.day(atMs: instants.lowerBound) == day)
            #expect(context.day(atMs: instants.upperBound - 1) == day)
        }
    }

    @Test func dayWithoutAMidnightStartsAtItsFirstInstant() {
        // Beirut moves its clocks forward at midnight.
        let context = DateContext.test("Asia/Beirut")
        let day = Day(year: 2026, month: 3, day: 29)
        let start = context.start(of: day)
        #expect(context.day(at: start) == day)
        #expect(context.day(at: start - 1) == day - 1)
    }

    @Test func periods() {
        let context = DateContext.test(firstWeekday: 2)
        let day = Day(year: 2027, month: 1, day: 13)
        #expect(ViewMode.day.period(containing: day, in: context) == day..<day + 1)
        #expect(ViewMode.week.period(containing: day, in: context) == day - 2..<day + 5)
    }

    @Test func aPeriodNamesTheYearOnlyWhenItIsNotThisOne() {
        let context = DateContext.test(firstWeekday: 2)
        let day = Day(year: 2027, month: 1, day: 13)
        func title(_ mode: ViewMode, _ day: Day, today: Day, _ context: DateContext) -> String {
            mode.title(for: day, today: today, in: context).replacing("\u{2009}", with: " ")
        }
        #expect(title(.month, day, today: day, context) == "January 2027")
        #expect(title(.week, day, today: day, context) == "January 11 – 17")
        #expect(title(.week, day, today: day - 365, context) == "January 11 – 17, 2027")
        #expect(title(.day, day, today: day, context) == "Wednesday, January 13")
        #expect(title(.day, day, today: day - 365, context) == "Wednesday, January 13, 2027")
        let newYear = Day(year: 2026, month: 12, day: 29)
        #expect(title(.week, newYear, today: newYear, .test()) == "Dec 27, 2026 – Jan 2, 2027")
        #expect(title(.day, newYear, today: day, .test(locale: "de_DE")) == "Dienstag, 29. Dezember 2026")
    }
}
