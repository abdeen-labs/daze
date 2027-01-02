import DazeFFI
import Foundation
import Testing

#if os(iOS)
    import UIKit
#endif

@testable import Daze

/// Page calculation tests for `PhonePosition` (January 13, 2027 is a Wednesday).
struct PhonePositionTests {
    let context = DateContext.test()
    let today = Day(year: 2027, month: 1, day: 13)

    private func day(_ month: Int, _ day: Int, _ year: Int = 2027) -> Day {
        Day(year: year, month: month, day: day)
    }

    @Test func eachViewTurnsByItsOwnPage() {
        #expect(PhonePosition(mode: .day, day: today).turned(by: 1).day == day(1, 14))
        let week = PhonePosition(mode: .week, day: today)
        #expect(week.page(in: context) == day(1, 10)..<day(1, 17))
        #expect(week.turned(by: 2).day == day(1, 27))
    }

    @Test(arguments: [PhoneViewMode.week, .day])
    func turningPagesKeepsBothSidesLoadedAndRarelyLoads(mode: PhoneViewMode) {
        var position = PhonePosition(mode: mode, day: today)
        var loaded = today..<today + 1
        var loads = 0
        for _ in 0..<20 {
            let days = position.daysToLoad(in: context, loaded: loaded)
            if days != loaded { loads += 1 }
            loaded = days
            for offset in -1...1 {
                let page = position.turned(by: offset).page(in: context)
                #expect(loaded.lowerBound <= page.lowerBound && loaded.upperBound >= page.upperBound)
            }
            position = position.turned(by: 1)
        }
        // A load lays out every page again, which a swipe shows as a stall.
        #expect(loads <= 5)
    }

    @Test func aTitleNamesTheMonthAndHasAShorterFormForNarrowHeaders() {
        func titles(_ mode: PhoneViewMode, _ day: Day) -> [String] {
            PhonePosition(mode: mode, day: day).titles(today: today, in: context)
        }
        #expect(titles(.day, today) == ["January", "Jan"])
        #expect(titles(.month, day(3, 1, 2028)) == ["March 2028", "Mar 2028"])
        #expect(titles(.week, day(1, 20)) == ["January", "Jan"])
        #expect(titles(.week, day(2, 1)) == ["Jan – Feb"])
        let newYear = titles(.week, day(12, 30, 2026))
        #expect(newYear[0].contains("Dec 2026") && newYear[0].contains("Jan 2027"))
        #expect(newYear.last == "Dec – Jan")
    }
}

/// Integration tests for `PhoneCalendar` navigation using sample data.
@MainActor
@Suite(.serialized)
struct PhoneCalendarTests {
    let today = Day(year: 2027, month: 1, day: 13)
    let defaults: UserDefaults

    init() {
        defaults = UserDefaults(suiteName: "dev.abdeen.calendar.tests.phone")!
        defaults.removePersistentDomain(forName: "dev.abdeen.calendar.tests.phone")
    }

    private func started() async -> PhoneCalendar {
        let phone = PhoneCalendar(model: await .started(), defaults: defaults)
        phone.start()
        return phone
    }

    @Test func changingTheViewKeepsTheDay() async {
        let phone = await started()
        phone.go(to: today + 2)
        phone.setMode(.week)
        #expect(phone.position.page(in: phone.model.clock.context) == today - 3..<today + 4)
        phone.setMode(.agenda)
        phone.setMode(.month)
        #expect(phone.position.day == today + 2)
    }

    @Test func aNewEventGoesOnTodayWhenItIsOnScreen() async {
        let phone = await started()
        phone.setMode(.week)
        phone.go(to: today - 1)
        #expect(phone.dayForNewEvent == today)
        phone.turn(by: 1)
        #expect(phone.dayForNewEvent == today + 6)
        // A month that does not contain today defaults to its first day.
        phone.setMode(.month)
        phone.go(to: Day(year: 2027, month: 4, day: 20))
        #expect(phone.dayForNewEvent == Day(year: 2027, month: 4, day: 1))
        phone.goToToday()
        #expect(phone.dayForNewEvent == today)
    }

    @Test func aDaySelectedInTheMonthStaysInPlaceAndGetsTheNewEvent() async {
        let phone = await started()
        phone.setMode(.month)
        phone.monthGridShare = 0.5
        phone.scrolled(to: phone.monthTop + 7)
        let top = phone.monthTop
        phone.select(today + 7)
        #expect(phone.position == PhonePosition(mode: .month, day: today + 7))
        #expect(phone.monthTop == top)
        #expect(phone.dayForNewEvent == today + 7)
    }

    @Test func selectingADayOfTheNextMonthShowsThatMonth() async {
        let phone = await started()
        phone.setMode(.month)
        let february = Day(year: 2027, month: 2, day: 4)
        phone.select(february)
        #expect(phone.position == PhonePosition(mode: .month, day: february))
        #expect(MonthScroll.month(at: phone.monthTop) == february.firstOfMonth)
    }

    @Test func todayIsOfferedOnlyWhileItIsOffScreen() async {
        let phone = await started()
        for mode in PhoneViewMode.allCases {
            phone.setMode(mode)
            #expect(phone.showsToday)
            phone.go(to: today + 60)
            #expect(!phone.showsToday)
            phone.goToToday()
            #expect(phone.showsToday)
        }
        // In agenda mode, visibility depends on the currently scrolled date range.
        phone.setMode(.agenda)
        phone.listed(today + 3...today + 6)
        #expect(!phone.showsToday && phone.position.day == today + 3)
        phone.listed(today - 1...today + 2)
        #expect(phone.showsToday)
    }

    @Test func scrollingTheMonthMovesToTheNextOneAndLoadsIt() async {
        let phone = await started()
        let march = Day(year: 2027, month: 3, day: 1)
        phone.go(to: today + 2)
        // Two weeks down, the top row is still in January, so the day is preserved.
        phone.scrolled(to: phone.monthTop + 14)
        #expect(phone.position.day == today + 2)
        phone.scrolled(to: march - 1)
        #expect(phone.position.day == march)
        #expect(await phone.model.wait { model in
            model.occurrences.contains { $0.days(in: model.clock.context).contains(march + 9) }
        })
        phone.goToToday()
        #expect(phone.position.day == today)
        #expect(phone.model.visibleDays.contains(today))
    }

    @Test func aRelaunchOpensTheSameViewOnToday() async {
        let phone = await started()
        phone.setMode(.week)
        phone.go(to: today + 40)
        let next = await started()
        #expect(next.position == PhonePosition(mode: .week, day: today))
        #expect(next.model.visibleDays.contains(today))
    }

    @Test func midnightMovesOnlySomeoneLookingAtToday() async {
        let phone = await started()
        phone.todayChanged(from: today, to: today + 1)
        #expect(phone.position.day == today + 1)
        phone.go(to: today + 5)
        phone.todayChanged(from: today + 1, to: today + 2)
        #expect(phone.position.day == today + 5)
    }

    @Test func theAgendaGrowsBothWays() async {
        let phone = await started()
        phone.setMode(.agenda)
        let before = phone.agendaDays
        #expect(before.contains(today))
        phone.showEarlierEvents()
        phone.showLaterEvents()
        #expect(phone.agendaDays.lowerBound < today && phone.agendaDays.upperBound > before.upperBound)
        #expect(phone.model.visibleDays == phone.agendaDays)
        #expect(await phone.model.wait { model in
            model.occurrences.contains { $0.days(in: model.clock.context).upperBound < today }
        })
    }

    @Test func theAgendaStopsLoadingWhereThereIsNothingMore() async {
        let phone = await started()
        phone.setMode(.agenda)
        // Agenda pagination repeatedly requests more days when empty; verify it hits a bounded limit.
        for _ in 0..<50 {
            phone.showEarlierEvents()
            phone.showLaterEvents()
        }
        let days = phone.agendaDays
        phone.showEarlierEvents()
        phone.showLaterEvents()
        #expect(phone.agendaDays == days)
    }

    @Test func everyMoveTurnsOnePage() async {
        let phone = await started()
        phone.setMode(.day)
        let (day, page) = (phone.position.day, phone.travel.page)
        phone.turn(by: 1)
        #expect(phone.position.day == day + 1)
        #expect(phone.travel.page == page + 1)
        phone.go(to: day)
        #expect(phone.travel.page == page)
        phone.go(to: day + 9)
        #expect(phone.travel.page == page + 1)
        phone.setMode(.week)
        phone.go(to: day)
        #expect(phone.travel.page == page)
        // Opening a day zooms into day view without changing the pager index.
        phone.openDay(day + 2)
        #expect(phone.travel.page == page)
    }

    @Test func theWeekStripTurnsOnlyWhenTheDayLeavesItsWeek() async {
        let phone = await started()
        phone.setMode(.day)
        let (day, page) = (phone.position.day, phone.weekTravel.page)
        phone.move(to: day + 2)
        #expect(phone.weekTravel.page == page)
        phone.move(to: day + 7)
        #expect(phone.weekTravel.page == page + 1)
        phone.goToToday()
        #expect(phone.weekTravel.page == page)
    }

    @Test func openDetailsFollowTheirEventAndCloseWhenItIsDeleted() async throws {
        let phone = await started()
        #expect(await phone.model.wait { $0.occurrences.contains { $0.title == "Roadmap review" } })
        let event = try #require(phone.model.occurrences.first { $0.title == "Roadmap review" })
        phone.open(event)
        #expect(await phone.model.shift(event, startBy: 60, endBy: 60))
        #expect(await phone.model.wait { $0.occurrences.contains { $0.title == event.title && $0.startMs != event.startMs } })
        phone.eventsReloaded()
        #expect(phone.openEvent?.startMs == event.startMs + 3_600_000)

        let (id, key) = (event.eventId, try #require(phone.openEvent).key)
        await phone.model.perform(.deleteEvent) {
            try $0.deleteEvent(eventId: id, key: key, scope: .allEvents, notifyGuests: false)
        }
        #expect(await phone.model.wait { !$0.occurrences.contains { $0.title == event.title } })
        phone.eventsReloaded()
        #expect(phone.openEvent == nil)
    }

    @Test func anotherOccurrenceOfASeriesNeverTakesOverTheDetails() async throws {
        let phone = await started()
        #expect(await phone.model.wait { $0.occurrences.filter { $0.title == "Team standup" }.count > 1 })
        let standups = phone.model.occurrences.filter { $0.title == "Team standup" }
        let others = phone.model.occurrences.filter { $0.id != standups[1].id }
        #expect(PhoneCalendar.current(standups[1], in: others) == nil)
        #expect(PhoneCalendar.current(standups[1], in: phone.model.occurrences) == standups[1])
    }
}

#if os(iOS)
    /// Verifies that `SidewaysSwipe` captures horizontal gestures without interfering with
    /// vertical list scrolling.
    @MainActor
    struct SidewaysSwipeTests {
        private final class Pan: UIPanGestureRecognizer {
            var movement = CGPoint.zero
            override func translation(in view: UIView?) -> CGPoint { movement }
        }

        @Test(arguments: [
            (CGPoint(x: -30, y: 8), true), (CGPoint(x: 30, y: -8), true),
            // Vertical scrolling is handled by the list.
            (CGPoint(x: 8, y: -30), false), (CGPoint(x: -8, y: 30), false),
        ])
        func onlyASidewaysMovementTakesTheTouch(movement: CGPoint, takes: Bool) {
            let pan = Pan()
            pan.movement = movement
            #expect(SidewaysSwipe.Coordinator().gestureRecognizerShouldBegin(pan) == takes)
        }
    }
#endif
