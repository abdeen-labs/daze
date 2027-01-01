import CoreGraphics
import SwiftUI
import Testing

@testable import Daze

struct DayColumnsTests {
    @Test(arguments: [
        DayColumns(count: 7), DayColumns(count: 7, wide: 3), DayColumns(count: 3),
    ])
    func columnsShareTheWidthAndAPointFindsItsColumn(columns: DayColumns) {
        let width: CGFloat = 703
        #expect(columns.edge(0, in: width) == 0)
        #expect(columns.edge(columns.count, in: width) == width)
        for column in 0..<columns.count {
            let (left, right) = (columns.edge(column, in: width), columns.edge(column + 1, in: width))
            #expect(left < right)
            #expect(columns.index(at: left, in: width) == column)
            #expect(columns.index(at: right - 1, in: width) == column)
        }
        #expect(columns.index(at: -20, in: width) == 0)
        #expect(columns.index(at: width + 20, in: width) == columns.count - 1)
    }

    @Test func onlyTheWideDayIsWider() {
        let columns = DayColumns(count: 7, wide: 3)
        let widths = (0..<7).map { columns.edge($0 + 1, in: 700) - columns.edge($0, in: 700) }
        for (index, width) in widths.enumerated() where index != 3 { #expect(width < widths[3] - 10) }
    }
}

struct FloatingPlacementTests {
    private let window = CGRect(x: 0, y: 0, width: 1000, height: 700)
    private let size = CGSize(width: 320, height: 400)

    private func card(by anchor: CGRect) -> CGRect {
        CGRect(origin: FloatingPlacement.side.origin(of: size, anchor: anchor, in: window), size: size)
    }

    @Test func aCardStandsBesideItsEvent() {
        let left = CGRect(x: 200, y: 100, width: 120, height: 50)
        #expect(card(by: left).minX > left.maxX)
        let right = CGRect(x: 850, y: 100, width: 120, height: 50)
        #expect(card(by: right).maxX < right.minX)
    }

    @Test(arguments: [
        CGRect(x: 0, y: 690, width: 1000, height: 60), CGRect(x: 0, y: -300, width: 1000, height: 2000),
        CGRect(x: 990, y: 650, width: 10, height: 10),
    ])
    func aCardStaysInTheWindow(anchor: CGRect) {
        #expect(window.contains(card(by: anchor)))
    }

    @Test func overlaysGrowFromWhatOpenedThem() {
        let button = CGRect(x: 800, y: 70, width: 100, height: 70)
        #expect(
            FloatingPlacement.beside(.leading).source(anchor: button, in: window.size)
                == UnitPoint(x: 0.8, y: 0.15))
        #expect(
            FloatingPlacement.beside(.trailing).source(anchor: button, in: window.size)
                == UnitPoint(x: 0.9, y: 0.15))
        #expect(
            FloatingPlacement.side.source(
                anchor: button.offsetBy(dx: 0, dy: 2000), in: window.size)
                == UnitPoint(x: 0.85, y: 1))
        #expect(FloatingPlacement.center.source(anchor: button, in: window.size) == .center)
    }
}

struct RibbonScaleTests {
    private let morning = 9 * 60..<10 * 60

    @Test func anEventOutsideTheUsualHoursHasRoomOnItsSide() {
        #expect(RibbonScale(showing: morning).minutes == RibbonScale.usual)
        #expect(RibbonScale(showing: 5 * 60 + 30..<6 * 60).minutes == 4 * 60..<RibbonScale.usual.upperBound)
        #expect(RibbonScale(showing: 22 * 60..<23 * 60 + 30).minutes.upperBound == 1440)
        #expect(RibbonScale(showing: 0..<60).minutes.lowerBound == 0)
    }

    @Test func aPointIsTheMinuteDrawnThere() {
        let scale = RibbonScale(showing: morning)
        for minute in stride(from: scale.minutes.lowerBound, through: scale.minutes.upperBound, by: 15) {
            #expect(scale.minute(x: scale.x(minute, width: 377), width: 377) == minute)
        }
    }

    @Test func theEndsResizeAndTheMiddleMoves() {
        let scale = RibbonScale(showing: morning)
        // One minute is one point.
        func part(_ minute: Int, of event: Range<Int>) -> RibbonScale.Part? {
            scale.part(
                at: CGFloat(minute - scale.minutes.lowerBound), of: event,
                width: CGFloat(scale.minutes.count), reach: 12)
        }
        #expect(part(9 * 60 + 2, of: morning) == .start)
        #expect(part(9 * 60 + 30, of: morning) == .whole)
        #expect(part(9 * 60 + 58, of: morning) == .end)
        #expect(part(12 * 60, of: morning) == nil)
        #expect(part(9 * 60 + 7, of: 9 * 60..<9 * 60 + 15) == .whole)
    }

    @Test func draggingSnapsAndStaysOnTheRibbon() {
        let scale = RibbonScale(showing: morning)
        #expect(scale.dragging(.whole, of: morning, by: 38) == 9 * 60 + 45..<10 * 60 + 45)
        #expect(scale.dragging(.whole, of: morning, by: 5000) == 20 * 60..<21 * 60)
        #expect(scale.dragging(.start, of: morning, by: 500) == 9 * 60 + 45..<10 * 60)
        #expect(scale.dragging(.end, of: morning, by: -500) == 9 * 60..<9 * 60 + 15)
        #expect(scale.dragging(.end, of: morning, by: 5000).upperBound == 21 * 60)
    }
}

/// Tests for scroll-container edge fade calculations.
struct EdgeFadeTests {
    @Test func anEdgeFadesOnlyWhereContentContinues() {
        func fade(at offset: CGFloat) -> EdgeFade {
            EdgeFade(offset: offset, contentHeight: 500, visibleHeight: 200)
        }
        #expect(fade(at: 0).top == 0 && fade(at: 0).bottom == 1)
        #expect(fade(at: 150).top == 1 && fade(at: 150).bottom == 1)
        #expect(fade(at: 300).top == 1 && fade(at: 300).bottom == 0)
        #expect(fade(at: 290).bottom > 0 && fade(at: 290).bottom < 1)
        // Overscrolled past top and bottom bounds.
        #expect(fade(at: -40).top == 0 && fade(at: 340).bottom == 0)
    }

    @Test func contentThatFitsNeverFades() {
        #expect(EdgeFade(offset: 0, contentHeight: 150, visibleHeight: 200) == EdgeFade())
    }

    @Test func rowsFadeOnlyWhileAnEdgeCutsThroughOne() {
        func fade(at offset: CGFloat) -> EdgeFade { EdgeFade(offset: offset, rowHeight: 100) }
        for boundary: CGFloat in [-100, 0, 300] { #expect(fade(at: boundary) == EdgeFade()) }
        for between: CGFloat in [-50, 50, 340] {
            #expect(fade(at: between).top == 1 && fade(at: between).bottom == 1)
        }
        // Near a row boundary from either direction; fade is symmetric.
        #expect(fade(at: 205).top > 0 && fade(at: 205).top < 1)
        #expect(abs(fade(at: 205).top - fade(at: 195).top) < 0.001)
    }
}

/// Tests for pinning the agenda reminders heading to the bottom edge while reminders are below the viewport.
struct PinnedHeadingTests {
    /// Computes pinning state for a 33pt heading positioned at y = 400 inside a 200pt viewport.
    private func heading(scrolledTo offset: CGFloat) -> PinnedHeading {
        PinnedHeading(below: 433 - offset - 200)
    }

    /// Rendered y-coordinate of the heading's bottom edge relative to the top of the viewport.
    private func bottom(scrolledTo offset: CGFloat) -> CGFloat {
        433 - offset - heading(scrolledTo: offset).lift
    }

    @Test func staysAtTheBottomUntilItsOwnPlaceIsVisible() {
        #expect(bottom(scrolledTo: 0) == 200 && heading(scrolledTo: 0).isPinned)
        #expect(bottom(scrolledTo: 232) == 200 && heading(scrolledTo: 232).isPinned)
        #expect(bottom(scrolledTo: 233) == 200 && !heading(scrolledTo: 233).isPinned)
        #expect(bottom(scrolledTo: 300) == 133 && !heading(scrolledTo: 300).isPinned)
    }

    @Test func bothFadesAreGoneWhereItSettlesIntoPlace() {
        let pinned = heading(scrolledTo: 100)
        #expect(pinned.fadeAbove == 1 && pinned.edgeFadeLimit == 0)
        let settling = heading(scrolledTo: 233)
        #expect(settling.fadeAbove == 0 && settling.edgeFadeLimit == 0)
        let settled = heading(scrolledTo: 300)
        #expect(settled.fadeAbove == 0 && settled.edgeFadeLimit == 1)
    }

    @Test(arguments: [0, 220, 233, 240, 300])
    func roundingNeverChangesHowItLooks(offset: CGFloat) {
        let exact = heading(scrolledTo: offset)
        #expect(exact.rounded.isPinned == exact.isPinned)
        #expect(exact.rounded.fadeAbove == exact.fadeAbove)
        #expect(exact.rounded.edgeFadeLimit == exact.edgeFadeLimit)
    }
}
