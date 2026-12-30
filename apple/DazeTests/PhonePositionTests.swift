import DazeFFI
import Foundation
import Testing

#if os(iOS)
    import UIKit
#endif

@testable import Daze

/// Where the iPhone's pages lead. January 13, 2027 is a Wednesday.
struct PhonePositionTests {
    let context = DateContext.test()
    let today = Day(year: 2027, month: 1, day: 13)

    private func day(_ month: Int, _ day: Int, _ year: Int = 2027) -> Day {
        Day(year: year, month: month, day: day)
    }

    private func turned(_ position: PhonePosition, by offset: Int) -> PhonePosition {
        let pages = position.pages(around: 3, in: context)
        return position.turned(to: pages[3 + offset], today: today, in: context)
    }

    @Test func eachViewTurnsByItsOwnPage() {
        #expect(turned(PhonePosition(mode: .day, day: today), by: 1).day == day(1, 14))
        #expect(turned(PhonePosition(mode: .days, day: today), by: -1).day == day(1, 10))
        let week = PhonePosition(mode: .days, day: today, isWide: true)
        #expect(week.page(in: context) == day(1, 10)..<day(1, 17))
        #expect(turned(week, by: 2).day == day(1, 27))
    }

    @Test func aMonthOpensOnTodayOrOnItsFirstDay() {
        let end = PhonePosition(mode: .month, day: day(1, 31))
        let february = turned(end, by: 1)
        #expect(february.day == day(2, 1))
        #expect(turned(february, by: -1).day == today)
        #expect(turned(end, by: -2).day == day(11, 1, 2026))
        // Letting go of the page where it was keeps the chosen day.
        #expect(turned(end, by: 0) == end)
    }

    @Test func thePagesOnBothSidesAreLoaded() {
        for mode in [PhoneViewMode.month, .days, .day] {
            for isWide in [false, true] {
                let position = PhonePosition(mode: mode, day: today, isWide: isWide)
                let loaded = position.daysToLoad(in: context)
                for offset in -1...1 {
                    let page = turned(position, by: offset).page(in: context)
                    let drawn = mode == .month ? PhoneMonth(containing: page.lowerBound, in: context).days : page
                    #expect(loaded.lowerBound <= drawn.lowerBound && loaded.upperBound >= drawn.upperBound)
                }
            }
        }
    }

    @Test func aNewEventGoesOnTodayWhenItIsOnScreenAndOnTheChosenDayInAMonth() {
        let days = PhonePosition(mode: .days, day: day(1, 12))
        #expect(days.dayForNewEvent(today: today, in: context) == today)
        #expect(turned(days, by: 1).dayForNewEvent(today: today, in: context) == day(1, 15))
        let month = PhonePosition(mode: .month, day: day(1, 20))
        #expect(month.dayForNewEvent(today: today, in: context) == day(1, 20))
    }

    @Test func aTitleNamesTheYearOnlyWhenItIsNotThisOne() {
        func title(_ mode: PhoneViewMode, _ day: Day) -> String {
            PhonePosition(mode: mode, day: day).title(today: today, in: context)
        }
        #expect(title(.day, today) == "Wednesday 13")
        #expect(title(.month, day(3, 1)) == "March")
        #expect(title(.month, day(3, 1, 2028)) == "March 2028")
        #expect(title(.days, day(1, 28)) == "January")
        #expect(title(.days, day(1, 30)) == "Jan – Feb")
        let newYear = title(.days, day(12, 30, 2026))
        #expect(newYear.contains("Dec 2026") && newYear.contains("Jan 2027"))
    }
}

/// The iPhone's navigation over a started app on sample data.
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

    @Test func turningThePhoneAndChangingTheViewKeepTheDay() async {
        let phone = await started()
        phone.select(today + 2)
        phone.setMode(.days)
        phone.setWide(true)
        #expect(phone.position.page(in: phone.model.clock.context) == today - 3..<today + 4)
        phone.setWide(false)
        #expect(phone.position.page(in: phone.model.clock.context) == today + 2..<today + 5)
        phone.setMode(.agenda)
        phone.setMode(.month)
        #expect(phone.position.day == today + 2)
    }

    @Test func swipingLoadsThePageItLandsOn() async {
        let phone = await started()
        let march = Day(year: 2027, month: 3, day: 1)
        phone.turned(to: march)
        #expect(phone.position.day == march)
        #expect(await phone.model.wait { model in
            model.occurrences.contains { $0.days(in: model.clock.context).contains(march + 9) }
        })
        phone.goToToday()
        #expect(phone.position.day == today)
        #expect(phone.model.visibleDays.contains(today))
    }

    @Test func aRelaunchOpensTheSameViewAndDay() async {
        let phone = await started()
        phone.setMode(.days)
        phone.go(to: today + 40)
        let next = await started()
        #expect(next.position.mode == .days)
        #expect(next.position.day == today + 40)
        #expect(next.model.visibleDays.contains(today + 40))
    }

    @Test func aRelaunchFromTodayOpensOnWhateverIsTodayThen() async {
        let phone = await started()
        phone.go(to: today + 40)
        phone.goToToday()
        let context = DateContext.test()
        let tomorrow = context.date(on: today + 1, hour: 9)
        let model = AppModel(
            engine: EngineClient { SampleEngine(today: tomorrow, context: context) },
            clock: SystemClock(now: tomorrow, context: context), defaults: defaults)
        #expect(PhoneCalendar(model: model, defaults: defaults).position.day == today + 1)
    }

    @Test func midnightMovesOnlySomeoneLookingAtToday() async {
        let phone = await started()
        phone.todayChanged(from: today, to: today + 1)
        #expect(phone.position.day == today + 1)
        phone.select(today + 5)
        phone.todayChanged(from: today + 1, to: today + 2)
        #expect(phone.position.day == today + 5)
    }

    @Test func theAgendaGrowsBothWays() async {
        let phone = await started()
        phone.setMode(.agenda)
        let before = phone.agendaDays
        #expect(before.lowerBound == today)
        phone.showEarlierEvents()
        phone.showLaterEvents()
        #expect(phone.agendaDays.lowerBound < today && phone.agendaDays.upperBound > before.upperBound)
        #expect(phone.model.visibleDays == phone.agendaDays)
        #expect(await phone.model.wait { model in
            model.occurrences.contains { $0.days(in: model.clock.context).upperBound < today }
        })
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
            try $0.deleteEvent(eventId: id, key: key, scope: .allEvents)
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
    struct PageSnapTests {
        @Test func aSwipeRestsOnTheNextPageHoweverFastItIs() {
            let snap = PageSnap(width: 750)
            let start: CGFloat = 200 * 750
            #expect(snap.rest(near: start + 300, from: start) == start)
            #expect(snap.rest(near: start + 400, from: start) == start + 750)
            #expect(snap.rest(near: start + 9000, from: start) == start + 750)
            #expect(snap.rest(near: start - 9000, from: start) == start - 750)
        }
    }

    /// Whether a list gives up a touch before it can count as a tap.
    @MainActor
    struct SidewaysSwipeTests {
        private final class Pan: UIPanGestureRecognizer {
            var movement = CGPoint.zero
            override func translation(in view: UIView?) -> CGPoint { movement }
        }

        @Test(arguments: [
            (CGPoint(x: -30, y: 8), true), (CGPoint(x: 30, y: -8), true),
            // Scrolling the list is left to the list.
            (CGPoint(x: 8, y: -30), false), (CGPoint(x: -8, y: 30), false),
        ])
        func onlyASidewaysMovementTakesTheTouch(movement: CGPoint, takes: Bool) {
            let pan = Pan()
            pan.movement = movement
            #expect(SidewaysSwipe.Coordinator().gestureRecognizerShouldBegin(pan) == takes)
        }
    }
#endif
