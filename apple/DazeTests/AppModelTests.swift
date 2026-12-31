import DazeFFI
import Foundation
import Synchronization
import Testing

@testable import Daze

@MainActor
struct AppModelTests {
    @Test func startsWithTheMonthLoaded() async {
        let model = await AppModel.started()
        #expect(model.phase == .ready)
        #expect(model.calendars.count == 6)
        #expect(!model.occurrences.isEmpty)
        #expect(model.periodTitle == "January 2027")
        #expect(CalendarGroup.groups(of: model.calendars).map(\.calendars.count) == [4, 2])
    }

    @Test func hidingACalendarReloadsThroughTheListener() async {
        let model = await AppModel.started()
        model.setVisible(false, calendarID: "work")
        #expect(await model.wait { $0.calendar(id: "work")?.visible == false })
        #expect(await model.wait { !$0.occurrences.contains { $0.calendarId == "work" } })
    }

    @Test func movingChangesWhatIsLoaded() async {
        let model = await AppModel.started()
        model.movePeriod(by: 1)
        #expect(model.periodTitle == "February 2027")
        #expect(await model.wait { $0.occurrences.contains { $0.title == "Valentine’s Day" } })
        model.goToToday()
        #expect(model.periodTitle == "January 2027")
        #expect(model.selectedDay == Day(year: 2027, month: 1, day: 13))
    }

    @Test func arrowKeysScrollNoFartherThanTheSelectedDay() async {
        let model = await AppModel.started()
        let top = model.visibleDays.lowerBound
        model.go(to: Day(year: 2027, month: 1, day: 29))
        model.moveSelectedDay(by: 8)
        // The first week of February is already visible in January's 6-week grid.
        #expect(model.selectedDay == Day(year: 2027, month: 2, day: 6))
        #expect(model.visibleDays.lowerBound == top)
        model.moveSelectedDay(by: 1)
        #expect(model.visibleDays == top + 7..<top + 49)
        model.go(to: Day(year: 2027, month: 1, day: 1))
        model.moveSelectedDay(by: -7)
        #expect(model.visibleDays.lowerBound == top - 7)
    }

    @Test func scrollingTheMonthChangesTheTitleAndLoadsAhead() async {
        let model = await AppModel.started()
        model.go(to: Day(year: 2027, month: 1, day: 13))
        let top = model.visibleDays.lowerBound
        model.scrollMonth(to: top + 7)
        #expect(model.periodTitle == "January 2027")
        #expect(model.selectedDay == Day(year: 2027, month: 1, day: 13))
        for week in 2...20 {
            let loaded = model.loadedDays
            model.scrollMonth(to: top + 7 * week)
            // Newly visible days were already preloaded.
            #expect(loaded.contains(model.visibleDays.lowerBound))
            #expect(loaded.contains(model.visibleDays.upperBound - 1))
        }
        #expect(model.periodTitle == "June 2027")
        #expect(await model.wait { model in
            model.occurrences.contains { $0.days(in: model.clock.context).overlaps(model.visibleDays) }
        })
        // New events target a visible day rather than an off-screen prior selection.
        #expect(model.selectedDay == nil)
        #expect(model.visibleDays.contains(model.focusedDay))
        model.goToToday()
        #expect(model.visibleDays.lowerBound == top)
    }

    @Test func steppingThroughEventsStaysOnScreen() async {
        let model = await AppModel.started()
        var count = 0
        while model.selectNextOccurrence(backward: false), count < 1000 {
            count += 1
            #expect(model.visibleDays.contains(model.selectedDay!))
        }
        #expect(count > 0 && count < 1000)
    }

    @Test func newEventsOpenTheEditor() async {
        let model = await AppModel.started()
        let day = Day(year: 2027, month: 1, day: 20)
        model.createEvent(on: day, allDay: true)
        #expect(await model.wait { $0.editorRequest != nil })
        #expect(
            model.editorRequest?.draft.time
                == .allDay(start: day.localDate, end: (day + 1).localDate))
    }

    @Test func doubleClickingADayNumberOpensTheDay() async {
        let model = await AppModel.started()
        let day = Day(year: 2027, month: 1, day: 20)
        model.clickNumber(of: day, count: 1)
        #expect(model.selectedDay == day)
        #expect(model.viewMode == .month)
        model.clickNumber(of: day, count: 2)
        #expect(model.viewMode == .day)
        #expect(model.visibleDays == day..<day + 1)
        // Clicking the day number never opens the editor, unlike the rest of the cell.
        try? await Task.sleep(for: .milliseconds(100))
        #expect(model.editorRequest == nil)
    }

    @Test func turningThePageHasItsEventsAtOnce() async {
        let model = await AppModel.started()
        model.setViewMode(.week)
        let (page, week) = (model.travel.page, model.visibleDays.lowerBound)
        model.movePeriod(by: 1)
        #expect(model.travel.page > page)
        #expect(model.loadedDays.contains(model.visibleDays.upperBound))
        #expect(model.occurrences.contains {
            $0.days(in: model.clock.context).overlaps(model.visibleDays)
        })
        model.movePeriod(by: -1)
        #expect(model.travel.page == page)
        #expect(model.visibleDays.lowerBound == week)
        // Switching view modes keeps the current page index.
        model.setViewMode(.day)
        #expect(model.travel.page == page)
    }

    @Test func aDoubleClickEditsInsteadOfOpeningDetails() async throws {
        let model = await AppModel.started()
        let event = try #require(model.occurrences.first { $0.title == "Dentist" })
        let day = Day(year: 2027, month: 1, day: 13)
        let anchor = DetailPresentation.Anchor.chip(week: day - 3)
        model.click(event, count: 1, on: day, anchor: anchor)
        #expect(model.selectedOccurrenceID == event.id)
        #expect(model.openDetail == nil)
        model.click(event, count: 2, on: day, anchor: anchor)
        #expect(await model.wait { $0.editorRequest?.draft.title == "Dentist" })
        #expect(model.openDetail == nil)
    }

    @Test func aFailureBecomesANotice() async {
        let model = await AppModel.started(engine: SampleEngine(empty: true))
        #expect(model.calendars.isEmpty)
        model.createEvent()
        #expect(await model.wait { $0.notice != nil })
        #expect(model.notice?.title == "Couldn’t create event")
        #expect(model.editorRequest == nil)
    }

    @Test func aFailedStartCanBeRetried() async {
        let attempts = Mutex(0)
        let client = EngineClient {
            let attempt = attempts.withLock { $0 += 1; return $0 }
            if attempt == 1 { throw DazeError.Internal(message: "no") }
            return SampleEngine(empty: true)
        }
        let model = AppModel(engine: client, defaults: UserDefaults(suiteName: "dev.abdeen.calendar.tests")!)
        await model.start()
        guard case .failed = model.phase else {
            Issue.record("expected a failure")
            return
        }
        await model.start()
        #expect(model.phase == .ready)
    }

    @Test func theEngineNeverRunsOnTheMainThread() async throws {
        let client = EngineClient { SampleEngine(empty: true) }
        #expect(try await client.run { _ in Thread.isMainThread } == false)
        #expect(try await client.runAsync { _ in pthread_main_np() == 1 } == false)
    }

    @Test func aScopeIsAskedForOnlyWhenNeeded() async {
        let prompter = EditScopePrompter()
        #expect(await prompter.scope(for: .save, title: "", isRecurring: false) == .allEvents)
        #expect(await prompter.scope(for: .move, title: "", isRecurring: false) == .allEvents)
    }
}
