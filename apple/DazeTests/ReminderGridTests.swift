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

    private func place(
        _ minutes: [Int], over blocks: [OverlapLayout.Placed] = []
    ) -> [ReminderStacks.Placed] {
        let entries = minutes.enumerated().map {
            ReminderEntry(.test("\($0.offset)", minute: $0.element), on: day)
        }
        return ReminderStacks.place(entries, over: blocks, in: geometry, height: 20)
    }

    private func block(
        _ span: ClosedRange<Int>, column: Int = 0, of count: Int = 1
    ) -> OverlapLayout.Placed {
        OverlapLayout.Placed(
            piece: WallSpan.Piece(
                occurrenceID: "\(span)", day: day, start: span.lowerBound, end: span.upperBound,
                continuesBefore: false, continuesAfter: false),
            column: column, width: 1, columnCount: count)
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

    @Test func itLeavesTheTitleOfAnEventReadable() throws {
        // Two adjacent events where the second starts later.
        let blocks = [block(540...720, column: 0, of: 2), block(600...720, column: 1, of: 2)]
        let beside = try #require(place([540], over: blocks).first)
        let first = geometry.frame(of: blocks[0])
        #expect(geometry.frame(of: beside).minX >= first.maxX)

        // Below an event's header, the reminder can overlap most of the event's body.
        let long = block(540...900)
        let over = geometry.frame(of: try #require(place([780], over: [long]).first))
        let body = geometry.frame(of: long)
        #expect(over.minX > body.minX)
        #expect(over.width > 0.8 * body.width)

        // At the start of a full-width event, offset the reminder so the event title remains legible.
        let atStart = geometry.frame(of: try #require(place([540], over: [long]).first))
        #expect(atStart.minX > body.minX + 0.3 * body.width)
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
