import CoreGraphics
import DazeFFI
import Foundation
import Testing

@testable import Daze

struct TimeDragTests {
    let day = Day(year: 2027, month: 1, day: 13)

    private func span(_ start: Int, _ end: Int) -> WallSpan {
        WallSpan(
            start: WallSpan.minutes(at: day, minute: start), end: WallSpan.minutes(at: day, minute: end))
    }

    private func drag(
        _ kind: TimeDrag.Kind, from: Double, to: Double, days: Int = 0, startingOn first: Int = 0
    ) -> TimeDrag {
        TimeDrag(
            kind: kind, from: GridPoint(day: day + first, minute: from),
            to: GridPoint(day: day + first + days, minute: to))
    }

    private func change(_ drag: TimeDrag) -> [Int]? {
        drag.change.map { [$0.start, $0.end] }
    }

    @Test func snapping() {
        #expect(TimeDrag.snappedDown(0) == 0)
        #expect(TimeDrag.snappedDown(14.9) == 0)
        #expect(TimeDrag.snappedDown(569) == 555)
        #expect(TimeDrag.snappedDown(1440) == 1425)
    }

    @Test func creating() {
        #expect(drag(.create, from: 548, to: 607).span == span(540, 615))
        // Upward, and too short to be more than one step.
        #expect(drag(.create, from: 607, to: 548).span == span(540, 615))
        #expect(drag(.create, from: 541, to: 544).span == span(540, 555))
        // It stays on the day it began and inside it.
        #expect(drag(.create, from: 1300, to: 1440, days: 2).span == span(1290, 1440))
        #expect(drag(.create, from: 1440, to: 1440).span == span(1425, 1440))
        #expect(drag(.create, from: 20, to: 0).span == span(0, 30))
        #expect(drag(.create, from: 20, to: 0).change == nil)
    }

    @Test func creatingByTouchStartsAtTheUsualLengthAndOnlyGrows() {
        let kind = TimeDrag.Kind.createByTouch(minutes: 60)
        #expect(drag(kind, from: 548, to: 548).span == span(540, 600))
        #expect(drag(kind, from: 548, to: 575).span == span(540, 600))
        #expect(drag(kind, from: 548, to: 650).span == span(540, 660))
        #expect(drag(kind, from: 548, to: 500).span == span(495, 600))
        // A press late in the evening still gives the whole length, past midnight.
        #expect(drag(kind, from: 1420, to: 1420).span == span(1410, 1470))
    }

    @Test func aFingerTakesTheBlockDrawnOnTop() {
        let geometry = TimeGridGeometry(days: day..<day + 2, width: 200, hourHeight: 60)
        func placed(_ id: String, _ start: Int, _ end: Int, on offset: Int = 0) -> OverlapLayout.Placed {
            .init(alone: WallSpan.Piece(
                occurrenceID: id, day: day + offset, start: start, end: end, continuesBefore: false,
                continuesAfter: false))
        }
        let blocks = [placed("long", 540, 720), placed("short", 600, 630), placed("next", 540, 600, on: 1)]
        func id(_ x: Double, _ y: Double) -> String? {
            geometry.block(at: CGPoint(x: x, y: y), among: blocks)?.piece.occurrenceID
        }
        #expect(id(40, 550) == "long")
        #expect(id(40, 610) == "short")
        #expect(id(140, 550) == "next")
        #expect(id(140, 610) == nil)
        var mirrored = geometry
        mirrored.isRightToLeft = true
        #expect(
            mirrored.block(at: CGPoint(x: 160, y: 550), among: blocks)?.piece.occurrenceID == "long")
    }

    @Test func moving() {
        let event = span(600, 660)
        #expect(change(drag(.move(event), from: 620, to: 650)) == [30, 30])
        #expect(change(drag(.move(event), from: 620, to: 642)) == [15, 15])
        #expect(change(drag(.move(event), from: 620, to: 625)) == nil)
        #expect(change(drag(.move(event), from: 620, to: 620, days: 2)) == [2880, 2880])
        #expect(change(drag(.move(event), from: 620, to: 590, days: -1)) == [-1470, -1470])
    }

    @Test func movingSnapsAnUnevenStartOnlyWhenItMovesInTime() {
        let event = span(607, 650)
        #expect(change(drag(.move(event), from: 620, to: 620, days: 1)) == [1440, 1440])
        #expect(change(drag(.move(event), from: 620, to: 640)) == [23, 23])
    }

    @Test func movingKeepsTheStartInsideItsDay() {
        let event = span(600, 660)
        #expect(drag(.move(event), from: 655, to: 0).span == span(0, 60))
        #expect(drag(.move(event), from: 605, to: 1440).span == span(1425, 1485))
        // Grabbed by its second day, an overnight event moves as a whole.
        let party = span(1260, 1560)
        #expect(
            change(drag(.move(party), from: 60, to: 120, days: 1, startingOn: 1)) == [1500, 1500])
    }

    @Test func resizingTheEnd() {
        let event = span(600, 660)
        #expect(change(drag(.resizeEnd(event), from: 659, to: 690)) == [0, 30])
        // No shorter than a step, no later than midnight, and sideways means nothing.
        #expect(change(drag(.resizeEnd(event), from: 659, to: 0)) == [0, -45])
        #expect(change(drag(.resizeEnd(event), from: 659, to: 1440)) == [0, 780])
        #expect(change(drag(.resizeEnd(event), from: 659, to: 660, days: 3)) == nil)
        // An event already shorter than a step isn't stretched by a drag that shrinks it.
        #expect(change(drag(.resizeEnd(span(600, 605)), from: 604, to: 500)) == nil)
        // The end of an overnight event stays in the day it is in.
        let party = span(1260, 1560)
        #expect(change(drag(.resizeEnd(party), from: 119, to: 0, startingOn: 1)) == [0, -120])
        #expect(change(drag(.resizeEnd(party), from: 119, to: 180, startingOn: 1)) == [0, 60])
        // One that ends at midnight can still be shortened.
        #expect(change(drag(.resizeEnd(span(1320, 1440)), from: 1439, to: 1380)) == [0, -60])
    }

    @Test func resizingTheStart() {
        let event = span(600, 660)
        #expect(change(drag(.resizeStart(event), from: 601, to: 570)) == [-30, 0])
        #expect(change(drag(.resizeStart(event), from: 601, to: 1440)) == [45, 0])
        #expect(change(drag(.resizeStart(event), from: 601, to: 0)) == [-600, 0])
        // The start of an overnight event stays in its own day.
        #expect(change(drag(.resizeStart(span(1260, 1560)), from: 1261, to: 1440)) == [165, 0])
    }

    @Test func movingWholeDays() {
        let drag = DayDrag(kind: .move(day...day + 2), from: day + 1, to: day - 3)
        #expect(drag.days == day - 4...day - 2)
        #expect(drag.change.map { [$0.start, $0.end] } == [-5760, -5760])
        #expect(DayDrag(kind: .move(day...day), from: day, to: day).change == nil)
    }

    @Test func aNewAllDayEventCoversTheDaysBetweenEitherWay() {
        #expect(DayDrag(kind: .create, from: day, to: day + 2).days == day...day + 2)
        #expect(DayDrag(kind: .create, from: day, to: day - 2).days == day - 2...day)
        #expect(DayDrag(kind: .create, from: day, to: day + 2).change == nil)
    }
}

/// 1440 points of grid, of which 500 show.
struct EdgeScrollTests {
    private func held(from start: CGFloat, to end: CGFloat, showing top: CGFloat = 400) -> EdgeScroll {
        var scroll = EdgeScroll(visible: top..<top + 500, contentHeight: 1440)
        scroll.take(at: CGPoint(x: 10, y: start))
        scroll.move(to: CGPoint(x: 10, y: end))
        return scroll
    }

    private func distance(_ scroll: EdgeScroll) -> CGFloat {
        var scroll = scroll
        let before = scroll.visible.lowerBound
        _ = scroll.advance(seconds: 0.1)
        return scroll.visible.lowerBound - before
    }

    @Test func itScrollsTowardTheEdgeAndFasterTheNearer() {
        #expect(distance(held(from: 650, to: 700)) == 0)
        #expect(distance(held(from: 650, to: 850)) > 0)
        #expect(distance(held(from: 650, to: 890)) > distance(held(from: 650, to: 850)))
        #expect(distance(held(from: 650, to: 410)) == -distance(held(from: 650, to: 890)))
        // Past the edge is no faster than on it.
        #expect(distance(held(from: 650, to: 2000)) == distance(held(from: 650, to: 900)))
    }

    @Test func somethingTakenNearAnEdgeStaysUntilTheFingerGoesThere() {
        #expect(distance(held(from: 880, to: 880)) == 0)
        #expect(distance(held(from: 880, to: 860)) == 0)
        #expect(distance(held(from: 880, to: 895)) > 0)
        #expect(distance(held(from: 420, to: 405)) < 0)
    }

    @Test func itStopsAtTheEndsOfTheDayAndWhenLetGo() {
        #expect(distance(held(from: 200, to: 5, showing: 3)) == -3)
        #expect(distance(held(from: 1200, to: 1440, showing: 940)) == 0)
        var scroll = held(from: 650, to: 890)
        scroll.letGo()
        let location = scroll.advance(seconds: 1)
        #expect(location == nil)
    }

    @Test func theFingerKeepsItsPlaceOnTheScreen() throws {
        var scroll = held(from: 650, to: 890)
        let first = scroll.advance(seconds: 0.1)
        let second = scroll.advance(seconds: 0.1)
        #expect(try #require(second).y > #require(first).y)
        #expect(try #require(second).y - scroll.visible.lowerBound == 490)
    }
}

/// Positions in, commands out: what the gestures do, without a pointer.
@MainActor
struct GridDragSessionTests {
    let today = Day(year: 2027, month: 1, day: 13)

    /// A week at 100 points a day and 60 points an hour, so a point is a minute.
    private func started() async -> (AppModel, GridDragSession) {
        let model = await AppModel.started()
        model.setViewMode(.week)
        _ = await model.wait { model in
            model.occurrences.allSatisfy {
                $0.days(in: model.clock.context).upperBound >= model.visibleDays.lowerBound
            }
        }
        let session = GridDragSession()
        session.geometry = TimeGridGeometry(days: model.visibleDays, width: 700, hourHeight: 60)
        return (model, session)
    }

    private func occurrence(_ title: String, in model: AppModel) throws -> OccurrenceView {
        try #require(model.occurrences.first { $0.title == title })
    }

    @Test func aDragMovesTheEventAndKeepsThePreviewUntilTheReload() async throws {
        let (model, session) = await started()
        let context = model.clock.context
        let lunch = try occurrence("Lunch with Priya", in: model)
        let span = lunch.wallSpan(in: context)
        let start = CGPoint(x: 350, y: 760)
        session.update(.move(span), lunch, from: start, to: CGPoint(x: 350, y: 765), in: model)
        #expect(model.selectedOccurrenceID == lunch.id)
        session.update(.move(span), lunch, from: start, to: CGPoint(x: 450, y: 820), in: model)
        let moved = try #require(session.timeDrag?.span)
        #expect(moved == WallSpan(start: span.start + 1500, end: span.end + 1500))

        let save = session.end(in: model)
        #expect(session.timeDrag != nil)
        #expect(await model.wait { $0.occurrences.contains { $0.wallSpan(in: context) == moved } })
        session.reloaded()
        await save?.value
        #expect(session.drag == nil && session.occurrence == nil)
    }

    @Test func escapeCancelsUntilThePointerLetsGo() async throws {
        let (model, session) = await started()
        let lunch = try occurrence("Lunch with Priya", in: model)
        let span = lunch.wallSpan(in: model.clock.context)
        let start = CGPoint(x: 350, y: 760)
        session.update(.move(span), lunch, from: start, to: CGPoint(x: 350, y: 860), in: model)
        #expect(session.cancel())
        #expect(!session.cancel())
        session.update(.move(span), lunch, from: start, to: CGPoint(x: 350, y: 900), in: model)
        #expect(session.drag == nil)
        #expect(session.end(in: model) == nil)
        #expect(try occurrence("Lunch with Priya", in: model) == lunch)
        // The next drag works.
        session.update(.move(span), lunch, from: start, to: CGPoint(x: 350, y: 860), in: model)
        #expect(session.drag != nil)
        // And one that the system takes away leaves nothing behind.
        session.gestureStopped(session.gestureCount)
        #expect(session.drag == nil)
    }

    @Test func aCancelledScopePromptPutsTheEventBack() async throws {
        let (model, session) = await started()
        let standup = try occurrence("Team standup", in: model)
        #expect(standup.isRecurring)
        let span = standup.wallSpan(in: model.clock.context)
        session.update(
            .resizeEnd(span), standup, from: CGPoint(x: 150, y: 584),
            to: CGPoint(x: 150, y: 620), in: model)
        let save = session.end(in: model)
        #expect(session.drag != nil)
        await Task.yield()
        // Only the dialog can answer, but a newer question cancels the one before it.
        Task {
            _ = await model.scopePrompter.scope(for: .move, title: "", isRecurring: true)
        }
        await save?.value
        #expect(session.drag == nil)
        #expect(try occurrence("Team standup", in: model) == standup)
    }

    @Test func readOnlyEventsStayPut() async throws {
        let (model, session) = await started()
        var lunch = try occurrence("Lunch with Priya", in: model)
        lunch.canEdit = false
        session.update(
            .move(lunch.wallSpan(in: model.clock.context)), lunch, from: .zero,
            to: CGPoint(x: 300, y: 300), in: model)
        #expect(session.drag == nil)
        #expect(session.end(in: model) == nil)
    }

    @Test func draggingEmptySpaceOpensTheEditor() async throws {
        let (model, session) = await started()
        session.update(
            .create, nil, from: CGPoint(x: 550, y: 482), to: CGPoint(x: 560, y: 570), in: model)
        #expect(session.occurrence == nil)
        let opening = session.end(in: model)
        // Keep the drag preview visible until the editor finishes opening.
        #expect(session.drag != nil)
        await opening?.value
        #expect(session.drag == nil)
        guard case .timed(let start, _, let end, _) = try #require(model.editorRequest).draft.time
        else {
            Issue.record("expected a timed draft")
            return
        }
        #expect(start.day == 15)
        #expect([start.hour, start.minute, end.hour, end.minute] == [8, 0, 9, 30])
    }

    @Test func draggingAcrossTheAllDaySectionOpensTheEditorOnThoseDays() async throws {
        let (model, session) = await started()
        session.updateDays(nil, from: CGPoint(x: 550, y: 5), to: CGPoint(x: 350, y: 5), in: model)
        await session.end(in: model)?.value
        #expect(session.drag == nil)
        guard case .allDay(let start, let end) = try #require(model.editorRequest).draft.time else {
            Issue.record("expected an all-day draft")
            return
        }
        // The end is the day after the last.
        #expect([start.day, end.day] == [13, 16])
    }

    @Test func anEventHeldAtTheEdgeMovesOnWithTheScrollingGrid() async throws {
        let (model, session) = await started()
        let lunch = try occurrence("Lunch with Priya", in: model)
        let span = lunch.wallSpan(in: model.clock.context)
        var scroll = EdgeScroll(visible: 400..<900, contentHeight: 1440)
        let start = CGPoint(x: 350, y: 760)
        scroll.take(at: start)
        session.update(.move(span), lunch, from: start, to: start, in: model)
        let edge = CGPoint(x: 350, y: 895)
        scroll.move(to: edge)
        session.update(.move(span), lunch, from: start, to: edge, in: model)
        while let location = scroll.advance(seconds: 0.05) {
            session.update(.move(span), lunch, from: start, to: location, in: model)
        }
        // The grid went from 400 to 940, its end, and the finger from 760 to 895 on top of that.
        #expect(session.timeDrag?.change.map { [$0.start, $0.end] } == [675, 675])
        session.cancel()
    }

    @Test func aDoubleClickMakesAnEventOfTheDefaultLength() async throws {
        let (model, _) = await started()
        model.click(GridPoint(day: today + 1, minute: 919), count: 1)
        #expect(model.selectedDay == today + 1)
        model.click(GridPoint(day: today + 1, minute: 919), count: 2)
        #expect(await model.wait { $0.editorRequest != nil })
        guard case .timed(let start, _, let end, _) = try #require(model.editorRequest).draft.time
        else {
            Issue.record("expected a timed draft")
            return
        }
        #expect([start.hour, start.minute] == [15, 15])
        #expect(end.hour * 60 + end.minute > 15 * 60 + 15)
    }

    @Test func allDayEventsMoveByWholeDays() async throws {
        let (model, session) = await started()
        let release = try occurrence("Release week", in: model)
        let days = release.days(in: model.clock.context)
        session.updateDays(
            release, from: CGPoint(x: 250, y: 5), to: CGPoint(x: 360, y: 5), in: model)
        #expect(session.dayDrag?.days == days.lowerBound + 1...days.upperBound + 1)
        let save = session.end(in: model)
        #expect(
            await model.wait { model in
                model.occurrences.first { $0.title == "Release week" }?
                    .days(in: model.clock.context).lowerBound == days.lowerBound + 1
            })
        session.reloaded()
        await save?.value
    }

    @Test func arrowsFollowTimeAndDays() async throws {
        let (model, _) = await started()
        let lunch = try occurrence("Lunch with Priya", in: model)
        model.select(lunch)
        model.moveSelectionInTimeGrid(.right)
        #expect(model.selectedDay == today + 1)
        #expect(model.selectedOccurrence?.title == "Quarterly planning")
        model.moveSelectionInTimeGrid(.down)
        #expect(model.selectedOccurrence?.title == "Book club")
        model.moveSelectionInTimeGrid(.up)
        #expect(model.selectedOccurrence?.title == "Quarterly planning")
        // Past the end of the week, the next one comes up.
        model.selectedOccurrenceID = nil
        model.selectedDay = today + 3
        model.moveSelectionInTimeGrid(.right)
        #expect(model.visibleDays.lowerBound == today + 4)
    }
}

/// The same path against the real engine, over a temporary database.
@MainActor
struct RealEngineDragTests {
    @Test(arguments: [
        // An ordinary day, the skipped hour, and the repeated one.
        (Day(year: 2027, month: 1, day: 13), 540, "2027-01-13T14:00:00Z"),
        (Day(year: 2027, month: 3, day: 14), 180, "2027-03-14T07:00:00Z"),
        (Day(year: 2027, month: 11, day: 7), 60, "2027-11-07T05:00:00Z"),
    ])
    func moving(day: Day, to minute: Int, expected: String) async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let context = DateContext.test()
        let database = folder.appending(path: "test.sqlite").path
        let suite = "dev.abdeen.calendar.tests.drag.\(day.number)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let model = AppModel(
            engine: EngineClient {
                try DazeEngine.open(
                    config: EngineConfig(databasePath: database, deviceZone: "America/New_York"),
                    secrets: NoSecrets())
            },
            clock: SystemClock(now: context.date(on: day, hour: 12), context: context),
            defaults: defaults)
        await model.start()
        model.setViewMode(.week)
        try await model.engine.run { engine in
            let calendar = try engine.createLocalCalendar(name: "Test", color: "#1A73E8")
            let start = context.date(on: day, hour: 8).ms
            var draft = try engine.draftForNewEvent(
                startMs: start, endMs: start + 3_600_000, allDay: false)
            draft.title = "Event"
            draft.calendarId = calendar.id
            _ = try engine.saveEvent(draft: draft, scope: .allEvents)
        }
        #expect(await model.wait { !$0.occurrences.isEmpty })
        let event = try #require(model.occurrences.first)

        let session = GridDragSession()
        session.geometry = TimeGridGeometry(days: model.visibleDays, width: 700, hourHeight: 60)
        let x = Double(model.visibleDays.lowerBound.distance(to: day)) * 100 + 50
        session.update(
            .move(event.wallSpan(in: context)), event, from: CGPoint(x: x, y: 490),
            to: CGPoint(x: x, y: Double(490 - 480 + minute)), in: model)
        let save = session.end(in: model)
        #expect(await model.wait { $0.occurrences.first != event })
        session.reloaded()
        await save?.value
        let moved = try #require(model.occurrences.first)
        #expect(Date(ms: moved.startMs).formatted(.iso8601) == expected)
        let midnight = WallSpan.minutes(at: day, minute: 0)
        #expect(
            moved.wallSpan(in: context)
                == WallSpan(start: midnight + minute, end: midnight + minute + 60))
    }
}

private nonisolated final class NoSecrets: SecretStore, Sendable {
    func get(key: String) throws -> Data? { nil }
    func set(key: String, value: Data) throws {}
    func delete(key: String) throws {}
}
