import CoreGraphics
import DazeFFI
import Foundation
import SwiftUI
import Testing

@testable import Daze

struct WallTimeTests {
    let newYork = DateContext.test()

    /// The span between two instants given in UTC, as minutes after midnight on `day`.
    private func span(
        _ start: String, _ end: String, on day: Day, in context: DateContext
    ) throws -> ClosedRange<Int> {
        let span = context.wallSpan(
            from: try Date(start, strategy: .iso8601), to: try Date(end, strategy: .iso8601))
        let midnight = WallSpan.minutes(at: day, minute: 0)
        return span.start - midnight...span.end - midnight
    }

    @Test func ordinaryDay() throws {
        let day = Day(year: 2027, month: 1, day: 13)
        #expect(
            try span("2027-01-13T14:15:00Z", "2027-01-13T15:00:00Z", on: day, in: newYork)
                == 555...600)
    }

    @Test func skippedHourInMarch() throws {
        let day = Day(year: 2027, month: 3, day: 14)
        // 1:30 to 3:30 lasts one hour; it keeps its labels.
        #expect(
            try span("2027-03-14T06:30:00Z", "2027-03-14T07:30:00Z", on: day, in: newYork)
                == 90...210)
        // One that ends as the clock jumps ends at 3:00, not inside the gap.
        #expect(
            try span("2027-03-14T06:00:00Z", "2027-03-14T07:00:00Z", on: day, in: newYork)
                == 60...180)
        // The rest of the day is where the clock says.
        #expect(
            try span("2027-03-14T13:00:00Z", "2027-03-14T14:00:00Z", on: day, in: newYork)
                == 540...600)
    }

    @Test func nothingIsPlacedInTheSkippedHour() {
        let day = Day(year: 2027, month: 3, day: 14)
        let gap = WallSpan.minutes(at: day, minute: 121)..<WallSpan.minutes(at: day, minute: 180)
        let start = newYork.start(of: day)
        for minute in 0..<(23 * 60) {
            #expect(!gap.contains(newYork.wallMinutes(at: start + Double(minute) * 60)))
        }
    }

    @Test func repeatedHourInNovember() throws {
        let day = Day(year: 2027, month: 11, day: 7)
        // Both passes of 1:00 to 1:30 share a place.
        for start in ["05", "06"] {
            #expect(
                try span(
                    "2027-11-07T\(start):00:00Z", "2027-11-07T\(start):30:00Z", on: day, in: newYork)
                    == 60...90)
        }
        // 12:30 to 2:30 lasts three hours; it keeps its labels.
        #expect(
            try span("2027-11-07T04:30:00Z", "2027-11-07T07:30:00Z", on: day, in: newYork)
                == 30...150)
        // From 1:45 in the first pass to 1:15 in the second: half an hour.
        #expect(
            try span("2027-11-07T05:45:00Z", "2027-11-07T06:15:00Z", on: day, in: newYork)
                == 105...135)
        #expect(
            try span("2027-11-07T14:00:00Z", "2027-11-07T15:00:00Z", on: day, in: newYork)
                == 540...600)
    }

    @Test func zonesWithHalfHourOffsets() throws {
        let day = Day(year: 2027, month: 1, day: 13)
        #expect(
            try span(
                "2027-01-13T03:30:00Z", "2027-01-13T04:15:00Z", on: day,
                in: .test("Asia/Kolkata")) == 540...585)
        // Lord Howe Island changes by half an hour: 2:00 becomes 2:30 on October 3, 2027.
        let howe = DateContext.test("Australia/Lord_Howe")
        #expect(
            try span(
                "2027-10-02T15:00:00Z", "2027-10-02T16:00:00Z", on: Day(year: 2027, month: 10, day: 3),
                in: howe) == 90...180)
    }

    @Test func chosenSpansBecomeInstants() throws {
        func instants(_ day: Day, _ start: Int, _ end: Int) -> [String] {
            let range = newYork.instants(
                of: WallSpan(
                    start: WallSpan.minutes(at: day, minute: start),
                    end: WallSpan.minutes(at: day, minute: end)))
            return [range.lowerBound, range.upperBound].map { $0.formatted(.iso8601) }
        }
        #expect(
            instants(Day(year: 2027, month: 1, day: 13), 555, 1440)
                == ["2027-01-13T14:15:00Z", "2027-01-14T05:00:00Z"])
        // Inside the skipped hour both ends move an hour later.
        #expect(
            instants(Day(year: 2027, month: 3, day: 14), 120, 165)
                == ["2027-03-14T07:00:00Z", "2027-03-14T07:45:00Z"])
        // From inside it to just after, the length is kept instead of turning negative.
        #expect(
            instants(Day(year: 2027, month: 3, day: 14), 150, 195)
                == ["2027-03-14T07:30:00Z", "2027-03-14T08:15:00Z"])
        // A repeated time is the first pass.
        #expect(
            instants(Day(year: 2027, month: 11, day: 7), 60, 90)
                == ["2027-11-07T05:00:00Z", "2027-11-07T05:30:00Z"])
    }

    @Test func splittingAtMidnight() {
        let day = Day(year: 2027, month: 1, day: 13)
        let days = day..<day + 7
        func pieces(_ start: Int, _ end: Int) -> [WallSpan.Piece] {
            WallSpan(
                start: WallSpan.minutes(at: day, minute: start),
                end: WallSpan.minutes(at: day, minute: end)
            ).pieces(of: "a", in: days)
        }
        func piece(_ offset: Int, _ start: Int, _ end: Int, before: Bool, after: Bool) -> WallSpan.Piece {
            .init(
                occurrenceID: "a", day: day + offset, start: start, end: end,
                continuesBefore: before, continuesAfter: after)
        }
        #expect(
            pieces(1260, 1560)
                == [
                    piece(0, 1260, 1440, before: false, after: true),
                    piece(1, 0, 120, before: true, after: false),
                ])
        // Ending exactly at midnight doesn't touch the next day.
        #expect(pieces(1380, 1440) == [piece(0, 1380, 1440, before: false, after: false)])
        #expect(pieces(600, 600) == [piece(0, 600, 600, before: false, after: false)])
        // From the evening before the first day, and out of view entirely.
        #expect(pieces(-60, 30) == [piece(0, 0, 30, before: true, after: false)])
        #expect(pieces(-60, 0).isEmpty)
        #expect(pieces(7 * 1440, 7 * 1440 + 30).isEmpty)
    }

    @Test func labels() {
        #expect(newYork.hourLabels.count == 23)
        #expect(newYork.hourLabels[8].hasSuffix("AM") && newYork.hourLabels[8].hasPrefix("9"))
        #expect(DateContext.test(locale: "de_DE").hourLabels[8] == "09:00")
        let day = Day(year: 2027, month: 3, day: 14)
        let german = DateContext.test(locale: "de_DE")
        func words(_ start: Int, _ end: Int) -> String {
            german.timeDescription(
                of: WallSpan(
                    start: WallSpan.minutes(at: day, minute: start),
                    end: WallSpan.minutes(at: day, minute: end)))
        }
        #expect(words(555, 600).contains("9:15") && words(555, 600).contains("10:00"))
        // Clock times are shown as they are drawn, with no date.
        #expect(words(1380, 1440) == "23:00 – 00:00")
    }
}

struct OverlapLayoutTests {
    let day = Day(year: 2027, month: 1, day: 13)

    /// Each event as [column, width, columns in its group].
    private func place(_ events: [(String, Int, Int)], minimum: Int = 23) -> [String: [Int]] {
        let pieces = events.map {
            WallSpan.Piece(
                occurrenceID: $0.0, day: day, start: $0.1, end: $0.2, continuesBefore: false,
                continuesAfter: false)
        }
        return Dictionary(
            uniqueKeysWithValues: OverlapLayout.place(pieces, minimum: minimum).shown.map {
                ($0.piece.occurrenceID, [$0.column, $0.width, $0.columnCount])
            })
    }

    @Test func eventsThatOnlyTouchKeepTheFullWidth() {
        #expect(
            place([("a", 540, 600), ("b", 600, 660), ("c", 900, 960)])
                == ["a": [0, 1, 1], "b": [0, 1, 1], "c": [0, 1, 1]])
    }

    @Test func nested() {
        #expect(
            place([("in", 570, 600), ("out", 540, 720), ("in2", 630, 660)])
                == ["out": [0, 1, 2], "in": [1, 1, 2], "in2": [1, 1, 2]])
    }

    @Test func chained() {
        // a overlaps b and b overlaps c, so c goes back to a's column.
        #expect(
            place([("a", 540, 600), ("b", 580, 660), ("c", 640, 700)])
                == ["a": [0, 1, 2], "b": [1, 1, 2], "c": [0, 1, 2]])
    }

    @Test func simultaneous() {
        #expect(
            place([("c", 540, 600), ("a", 540, 600), ("b", 540, 600)])
                == ["a": [0, 1, 3], "b": [1, 1, 3], "c": [2, 1, 3]])
    }

    @Test func aBlockWidensOverFreeColumns() {
        #expect(
            place([("a", 540, 720), ("b", 540, 600), ("c", 540, 600), ("d", 620, 700)])["d"]
                == [1, 2, 3])
    }

    @Test func shortEventsCountAsTheHeightTheyAreDrawn() {
        #expect(place([("a", 540, 545), ("b", 550, 600)])["b"] == [1, 1, 2])
        #expect(place([("a", 540, 545), ("b", 550, 600)], minimum: 5)["b"] == [0, 1, 1])
        // At the end of the day a short block moves up instead of running off the grid.
        let late = WallSpan.Piece(
            occurrenceID: "a", day: day, start: 1435, end: 1440, continuesBefore: false,
            continuesAfter: false)
        #expect(OverlapLayout.drawnMinutes(of: late, minimum: 23) == 1417..<1440)
    }

    private func piece(_ id: String, _ start: Int, _ end: Int) -> WallSpan.Piece {
        WallSpan.Piece(
            occurrenceID: id, day: day, start: start, end: end, continuesBefore: false,
            continuesAfter: false)
    }

    @Test func whatDoesNotFitGoesBehindMore() throws {
        let crowd = [
            piece("a", 540, 720), piece("b", 550, 600), piece("c", 560, 620), piece("d", 570, 640),
        ]
        #expect(OverlapLayout.place(crowd, minimum: 23, most: 4).more.isEmpty)
        let placed = OverlapLayout.place(crowd, minimum: 23, most: 3)
        #expect(placed.shown.map(\.piece.occurrenceID) == ["a", "b"])
        #expect(placed.shown.map(\.columnCount) == [3, 3])
        let more = try #require(placed.more.first)
        #expect(more.hidden == ["c", "d"])
        // The overflow indicator occupies the column and combined time span of the hidden events.
        #expect(more.placed.column == 2)
        #expect(more.placed.piece.start == 560 && more.placed.piece.end == 640)
    }

    @Test func onlyTheCrowdedPartOfADayHidesEvents() {
        // "late" only overlaps "long", so it fits in its own column even though the morning cluster overflows.
        let placed = OverlapLayout.place(
            [
                piece("long", 540, 900), piece("x", 540, 600), piece("y", 540, 600),
                piece("late", 700, 760), piece("evening", 1080, 1140),
            ], minimum: 23, most: 2)
        #expect(Set(placed.shown.map(\.piece.occurrenceID)) == ["long", "late", "evening"])
        #expect(placed.more.map(\.hidden) == [["x", "y"]])
    }

    @Test(arguments: ["a", "b", "c", "d"])
    func aKeptEventIsNeverHidden(id: String) {
        let crowd = ["a", "b", "c", "d"].map { piece($0, 540, 600) }
        let placed = OverlapLayout.place(crowd, minimum: 23, most: 2, keeping: id)
        #expect(placed.shown.map(\.piece.occurrenceID) == [id])
        #expect(placed.more.map(\.hidden.count) == [3])
    }

    /// Fuzz test: across arbitrary event sets and column limits, placed blocks and overflow
    /// indicators never overlap, and every event is either shown or accounted for in overflow.
    @Test(arguments: [2, 3, 5, .max])
    func blocksNeverOverlap(most: Int) {
        var random = SeededRandom(state: 7)
        for _ in 0..<50 {
            let pieces = (0..<40).map { index in
                let start = Int.random(in: 0..<1400, using: &random)
                return WallSpan.Piece(
                    occurrenceID: "\(index)", day: day, start: start,
                    end: min(1440, start + .random(in: 0...240, using: &random)),
                    continuesBefore: false, continuesAfter: false)
            }
            let geometry = TimeGridGeometry(days: day..<day + 1, width: 2000, hourHeight: 48)
            let placed = OverlapLayout.place(
                pieces, minimum: TimeGridGeometry.minimumMinutes(hourHeight: 48), most: most,
                keeping: "20")
            #expect(placed.shown.contains { $0.piece.occurrenceID == "20" })
            #expect(
                Set(placed.shown.map(\.piece.occurrenceID) + placed.more.flatMap(\.hidden)).count == 40)
            let frames = (placed.shown + placed.more.map(\.placed)).map(geometry.frame)
            for (index, frame) in frames.enumerated() {
                #expect(!frames[(index + 1)...].contains { $0.intersects(frame) })
            }
        }
    }
}

private struct SeededRandom: RandomNumberGenerator {
    var state: UInt64

    mutating func next() -> UInt64 {
        state = state &* 6_364_136_223_846_793_005 &+ 1_442_695_040_888_963_407
        return state ^ (state >> 31)
    }
}

struct TimeGridGeometryTests {
    let day = Day(year: 2027, month: 1, day: 10)
    var week: TimeGridGeometry { .init(days: day..<day + 7, width: 700, hourHeight: 48) }

    @Test func pointsAndMinutes() {
        #expect(week.y(minute: 570) == 456)
        #expect(week.point(at: CGPoint(x: 250, y: 456)) == GridPoint(day: day + 2, minute: 570))
        // Outside the grid is its nearest edge.
        #expect(week.point(at: CGPoint(x: -5, y: -9)) == GridPoint(day: day, minute: 0))
        #expect(week.point(at: CGPoint(x: 900, y: 5000)) == GridPoint(day: day + 6, minute: 1440))
        var mirrored = week
        mirrored.isRightToLeft = true
        #expect(mirrored.day(atX: 10) == day + 6)
    }

    @Test func frames() {
        let piece = WallSpan.Piece(
            occurrenceID: "a", day: day + 1, start: 600, end: 660, continuesBefore: false,
            continuesAfter: false)
        let (left, right) = (
            week.frame(of: .init(piece: piece, column: 0, width: 1, columnCount: 2)),
            week.frame(of: .init(piece: piece, column: 1, width: 1, columnCount: 2))
        )
        // Positioned side by side with an inter-column gap inside the event's day and hour bounds.
        #expect(left.maxX < right.minX)
        #expect(week.day(atX: left.minX) == day + 1 && week.day(atX: right.maxX) == day + 1)
        #expect(left.minY >= week.y(minute: 600) && left.maxY < week.y(minute: 660))
        let short = WallSpan.Piece(
            occurrenceID: "a", day: day, start: 600, end: 605, continuesBefore: false,
            continuesAfter: false)
        #expect(week.blockHeight(of: short) >= 17)
    }

    @Test(arguments: [
        ("Team standup", LayoutDirection.leftToRight), ("פגישה", .rightToLeft),
        ("🎉 حفلة at 5", .rightToLeft), ("5 km נסיעה", .leftToRight), ("10:30 🎉", nil),
    ] as [(String, LayoutDirection?)])
    func aTitleReadsTheWayItsFirstLetterDoes(title: String, direction: LayoutDirection?) {
        #expect(title.readingDirection == direction)
    }

    @Test func aWiderDayFitsMoreEventsSideBySide() {
        func most(_ width: CGFloat, days count: Int = 1, _ density: GridDensity = .regular) -> Int {
            TimeGridGeometry(
                days: day..<day + count, width: width, hourHeight: 48, density: density
            ).mostColumns(on: day)
        }
        #expect(most(900) > most(300))
        #expect(most(300) > most(300, days: 7))
        // Even at narrow widths, reserve at least two columns so one event fits beside the overflow indicator.
        #expect(most(300, days: 7) == 2)
        #expect(most(350, days: 7, .compact) == 2)
    }

    @Test func scrolling() {
        #expect(TimeGridGeometry.openingMinute(now: nil) == 450)
        #expect(TimeGridGeometry.openingMinute(now: 900) == 780)
        #expect(TimeGridGeometry.openingMinute(now: 30) == 0)
        #expect(TimeGridGeometry.offset(showing: 100..<140, in: 90..<500) == nil)
        #expect(TimeGridGeometry.offset(showing: 100..<140, in: 300..<700) == 88)
        #expect(TimeGridGeometry.offset(showing: 800..<840, in: 300..<700) == 452)
        #expect(TimeGridGeometry.offset(showing: 800..<1400, in: 300..<700) == 788)
    }
}
