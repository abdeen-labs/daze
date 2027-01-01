import CoreGraphics
import DazeFFI
import Foundation
import Testing

@testable import Daze

private let day = Day(year: 2027, month: 1, day: 13)

nonisolated extension ReminderView {
    fileprivate static func test(_ id: String, on day: Day = day, minute: Int? = nil) -> ReminderView {
        ReminderView(
            id: id, key: "", listId: "home", title: id, color: "#336699",
            due: ReminderDueView(day: day, minute: minute), dueMs: nil, overdueMs: nil,
            isCompleted: false, repeats: false, priority: .none, canEdit: true)
    }
}

struct ReminderDragTests {
    private func drag(
        _ due: ReminderDueView, from: ReminderDrag.Place, to: ReminderDrag.Place
    ) -> ReminderDueView? {
        ReminderDrag(due: due, from: from, to: to).target
    }

    @Test func movingBetweenDaysKeepsTheKindOfDueDate() {
        #expect(
            drag(.init(day: day, minute: nil), from: .day(day), to: .day(day + 2))
                == .init(day: day + 2, minute: nil))
        // Overdue timed reminders appear in today's all-day section and keep their time when dragged across days.
        #expect(
            drag(.init(day: day - 3, minute: 540), from: .day(day), to: .day(day + 1))
                == .init(day: day + 1, minute: 540))
    }

    @Test func theTimeGridGivesATimeAndTheAllDaySectionTakesItAway() {
        #expect(
            drag(
                .init(day: day, minute: nil), from: .day(day),
                to: .time(GridPoint(day: day + 1, minute: 619)))
                == .init(day: day + 1, minute: 615))
        #expect(
            drag(
                .init(day: day, minute: 540), from: .time(GridPoint(day: day, minute: 545)),
                to: .day(day))
                == .init(day: day, minute: nil))
    }

    @Test func movingInTheGridFollowsThePointer() {
        #expect(
            drag(
                .init(day: day, minute: 540), from: .time(GridPoint(day: day, minute: 550)),
                to: .time(GridPoint(day: day + 1, minute: 612)))
                == .init(day: day + 1, minute: 600))
    }

    @Test func droppingItWhereItWasChangesNothing() {
        let point = GridPoint(day: day, minute: 550)
        #expect(drag(.init(day: day, minute: 540), from: .time(point), to: .time(point)) == nil)
        // Dropping an overdue reminder back on today is a no-op.
        #expect(drag(.init(day: day - 3, minute: nil), from: .day(day), to: .day(day)) == nil)
    }
}

struct ReminderStacksTests {
    let geometry = TimeGridGeometry(days: day..<day + 2, width: 600, hourHeight: 60)

    private func entries(_ minutes: [Int]) -> [ReminderEntry] {
        minutes.enumerated().map {
            ReminderEntry(.test("\($0.offset)", minute: $0.element), on: day)
        }
    }

    private func place(_ minutes: [Int]) -> [ReminderStacks.Placed] {
        ReminderStacks.place(entries(minutes), in: geometry, height: 20)
    }

    @Test func remindersAtOneTimeStackAndTheRestGoBehindMore() {
        let placed = place(Array(repeating: 540, count: 5))
        #expect(placed.map(\.entries.count) == [1, 1, 3])
        #expect(placed.map(\.isMore) == [false, false, true])
        for (upper, lower) in zip(placed, placed.dropFirst()) {
            #expect(lower.y >= upper.y + upper.height)
        }
    }

    @Test func aLaterReminderStaysAtItsTime() {
        let placed = place([540, 540, 720])
        #expect(placed.last?.y == geometry.y(minute: 720))
    }

    @Test func aStackBeforeMidnightStaysInsideTheDay() {
        let placed = place([1435, 1435, 1435])
        #expect(placed.allSatisfy { $0.y >= 0 && $0.y + $0.height <= 24 * 60 })
        for (upper, lower) in zip(placed, placed.dropFirst()) {
            #expect(lower.y >= upper.y + upper.height)
        }
    }

    @Test func aFingerFindsTheReminderUnderIt() throws {
        let placed = place([540, 720])
        let target = try #require(placed.last)
        let frame = geometry.frame(of: target)
        let found = geometry.reminder(at: CGPoint(x: frame.midX, y: frame.midY), among: placed)
        #expect(found == target)
        #expect(geometry.reminder(at: CGPoint(x: frame.midX, y: 5), among: placed) == nil)
    }
}

/// Tests for combined event and reminder layout within a day column.
struct GridContentsTests {
    private let context = DateContext.test()

    private func event(_ id: String, _ start: Int, _ end: Int) -> OccurrenceView {
        func ms(_ minute: Int) -> Int64 {
            context.date(on: day, hour: minute / 60, minute: minute % 60).ms
        }
        return OccurrenceView(
            id: id, eventId: id, seriesId: nil, key: "k", calendarId: "c", title: id, location: nil,
            color: "#1A73E8", startMs: ms(start), endMs: ms(end), allDay: nil, isRecurring: false,
            isOverride: false, status: .confirmed, isFree: false, rsvp: nil, hasGuests: false,
            hasConference: false, hasNotes: false, isBirthday: false, canEdit: true)
    }

    private func contents(
        _ events: [OccurrenceView], _ minutes: [Int], width: CGFloat = 400, keeping kept: String? = nil
    ) -> (GridContents, TimeGridGeometry) {
        let geometry = TimeGridGeometry(days: day..<day + 1, width: width, hourHeight: 60)
        let entries = minutes.map { ReminderEntry(.test("r\($0)", minute: $0), on: day) }
        return (
            GridContents(events, entries, in: geometry, context: context, keeping: kept), geometry
        )
    }

    /// Tests reminder placement at the start, middle, and near the end of an overlapping event.
    @Test(arguments: [540, 600, 690])
    func aReminderSitsBesideAnOverlappingEvent(minute: Int) throws {
        let (contents, geometry) = contents([event("long", 540, 700)], [minute])
        let block = geometry.frame(of: try #require(contents.blocks.first).placed)
        let chip = geometry.frame(of: try #require(contents.reminders.first))
        #expect(!chip.intersects(block))
        #expect(chip.width > 0.4 * (chip.width + block.width))
        #expect(chip.minY == geometry.y(minute: minute))
    }

    @Test func aReminderThatOnlyTouchesAnEventLeavesItsWidth() throws {
        let (contents, geometry) = contents([event("before", 540, 600)], [600])
        let block = geometry.frame(of: try #require(contents.blocks.first).placed)
        let chip = geometry.frame(of: try #require(contents.reminders.first))
        #expect(block.width == chip.width)
    }

    @Test func aCrowdCountsRemindersAndKeepsTheSelectedOne() throws {
        let events = ["a", "b", "c"].map { event($0, 540, 660) }
        let (crowded, _) = contents(events, [540], width: 100)
        let more = try #require(crowded.more.first)
        #expect(crowded.blocks.map(\.occurrence.id) == ["a"])
        #expect(more.occurrences.map(\.id) == ["b", "c"] && more.reminders.count == 1)

        let id = more.reminders[0].id
        let (selected, _) = contents(events, [540], width: 100, keeping: id)
        #expect(selected.reminders.map { $0.entries[0].id } == [id])
        #expect(selected.more.first?.count == 3)
    }
}

/// End-to-end reminder drag tests against `SampleEngine`.
@MainActor
struct ReminderDragSessionTests {
    private func started() async -> (AppModel, GridDragSession) {
        let context = DateContext.test()
        let now = context.date(on: day, hour: 9)
        let engine = SampleEngine(today: now, context: context, withReminders: true)
        let model = AppModel(
            engine: EngineClient { engine }, clock: SystemClock(now: now, context: context),
            defaults: UserDefaults(suiteName: "dev.abdeen.calendar.tests.reminderdrag")!,
            reminders: RemindersConnection(bridge: nil, state: .connected))
        model.setViewMode(.week)
        await model.start()
        _ = await model.wait { !$0.reminders.due.isEmpty }
        let session = GridDragSession()
        session.geometry = TimeGridGeometry(days: model.visibleDays, width: 700, hourHeight: 60)
        session.allDayHeight = 80
        session.scrolled = 480
        return (model, session)
    }

    /// The all-day section is 80 points high and the grid is scrolled to 8 AM, so 200 points
    /// from the top of the section is 10 AM.
    @Test func droppingADateOnTheGridGivesItTheTimeThere() async throws {
        let (model, session) = await started()
        let entry = try #require(model.reminderEntries.first { $0.minute == nil && !$0.isCarried })
        let x = session.geometry.edge(model.visibleDays.lowerBound.distance(to: entry.day)) + 50
        session.update(
            entry, isInGrid: false, from: CGPoint(x: x, y: 20), to: CGPoint(x: x, y: 200), in: model)
        #expect(session.reminderDrag?.shown.minute == 600)
        await session.end(in: model)?.value
        #expect(
            await model.wait { model in
                model.reminders.due.first { $0.id == entry.reminder.id }?.due
                    == ReminderDueView(day: entry.day, minute: 600)
            })
        #expect(session.drag == nil)
    }

    @Test func draggingAboveTheVisibleGridTakesTheTimeAway() async throws {
        let (model, session) = await started()
        let entry = try #require(
            model.reminderEntries.first { $0.minute != nil && $0.reminder.canEdit })
        let x = session.geometry.edge(model.visibleDays.lowerBound.distance(to: entry.day)) + 50
        let y = session.geometry.y(minute: entry.minute!)
        session.update(
            entry, isInGrid: true, from: CGPoint(x: x, y: y), to: CGPoint(x: x, y: 470), in: model)
        await session.end(in: model)?.value
        #expect(
            await model.wait { model in
                model.reminders.due.first { $0.id == entry.reminder.id }?.due
                    == ReminderDueView(day: entry.day, minute: nil)
            })
    }

    @Test func aReminderInAReadOnlyListStaysPut() async throws {
        let (model, session) = await started()
        let entry = try #require(model.reminderEntries.first { !$0.reminder.canEdit })
        session.update(
            entry, isInGrid: true, from: CGPoint(x: 50, y: 600), to: CGPoint(x: 350, y: 700),
            in: model)
        #expect(session.drag == nil)
    }
}
