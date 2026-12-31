import SwiftUI
import Testing

@testable import Daze

struct PageSwipeTests {
    private func turn(_ distance: CGFloat, speed: CGFloat = 0, width: CGFloat = 390) -> Int {
        var swipe = PageSwipe(width: width)
        swipe.move(by: distance)
        return swipe.turn(at: speed)
    }

    @Test func aPageTurnsWhenItWentFarEnoughOrFastEnough() {
        #expect(turn(190) == 0)
        #expect(turn(200) == 1)
        #expect(turn(-200) == -1)
        #expect(turn(40, speed: 900) == 1)
        #expect(turn(-40, speed: -900) == -1)
        // In wide windows, the turn threshold is capped rather than requiring half the window width.
        #expect(turn(210, width: 1400) == 1)
    }

    @Test func aFlickBackKeepsThePage() {
        #expect(turn(250, speed: -900) == 0)
        #expect(turn(30, speed: -3000) == 0)
    }

    @Test func oneSwipeStopsAtTheNextPage() {
        var swipe = PageSwipe(width: 300)
        swipe.move(by: 5000)
        #expect(swipe.pages == 1)
        // Reversing direction updates the page offset immediately.
        swipe.move(by: -150)
        #expect(swipe.pages == 0.5)
    }
}

#if os(macOS)
    struct ScrollSwipeTests {
        private func event(
            _ phase: ScrollSwipe.Event.Phase, _ x: CGFloat = 0, _ y: CGFloat = 0,
            at time: TimeInterval = 0
        ) -> ScrollSwipe.Event {
            ScrollSwipe.Event(phase: phase, movement: CGSize(width: x, height: y), time: time)
        }

        @Test func aSwipeTakesItsWholeGestureIncludingWhatFollows() {
            var swipe = ScrollSwipe()
            #expect(swipe.take(event(.touched)) == .hold)
            #expect(swipe.take(event(.moved, -2, 0.5)) == .hold)
            // Motion accumulated during direction disambiguation is preserved.
            #expect(swipe.take(event(.moved, -4, 1)) == .move(-6))
            // Vertical drift after committing to a horizontal swipe does not switch to scrolling.
            #expect(swipe.take(event(.moved, -1, 30, at: 1)) == .move(-1))
            #expect(swipe.take(event(.lifted, at: 2)) == .end(0))
            #expect(swipe.take(event(.momentum, -20)) == .ignore)
        }

        @Test func scrollingStaysScrolling() {
            var swipe = ScrollSwipe()
            #expect(swipe.take(event(.touched)) == .hold)
            #expect(swipe.take(event(.moved, 1, -8)) == .scroll)
            #expect(swipe.take(event(.moved, 40, 0)) == .scroll)
            #expect(swipe.take(event(.lifted)) == .scroll)
            #expect(swipe.take(event(.momentum, 0, -10)) == .scroll)
        }

        @Test func theSpeedIsThatOfTheLastMoment() {
            var swipe = ScrollSwipe()
            _ = swipe.take(event(.touched, -200, at: 0))
            for step in 1...4 {
                _ = swipe.take(event(.moved, -16, at: 1 + Double(step) * 0.02))
            }
            #expect(swipe.take(event(.lifted, at: 1.08)) == .end(-800))
        }

        @Test func aWheelTurnsOnePageAtATime() {
            var swipe = ScrollSwipe()
            #expect(swipe.take(event(.wheel, 0, -3, at: 5)) == .scroll)
            #expect(swipe.take(event(.wheel, -1, at: 5)) == .step(-1))
            #expect(swipe.take(event(.wheel, -1, at: 5.1)) == .ignore)
            #expect(swipe.take(event(.wheel, 1, at: 5.6)) == .step(1))
        }
    }

    /// Integration tests that dispatch synthetic scroll and magnification `NSEvent`s to verify
    /// calendar swipe handling ahead of the inner `NSScrollView`.
    @MainActor
    @Suite(.serialized)
    struct CalendarSwipeTests {
        private static let size = CGSize(width: 900, height: 700)

        @Test func swipingMovesToTheNextAndPreviousDayWithoutMovingTheHours() async throws {
            let model = await AppModel.started()
            model.setViewMode(.day)
            let day = model.focusedDay
            let window = try await show(CalendarContentView(), model)
            defer { window.close() }
            let hours = try #require(scrollView(in: window.contentView))
            let top = hours.contentView.bounds.origin.y

            try await swipe(-60, 1, times: 5, in: window) {
                #expect(hours.contentView.bounds.origin == CGPoint(x: 0, y: top))
                #expect(model.focusedDay == day)
            }
            #expect(model.focusedDay == day + 1)
            try await swipe(60, 1, times: 5, in: window)
            #expect(model.focusedDay == day)
            // Short swipes below the threshold do not change the day.
            try await swipe(-10, 0, times: 3, in: window)
            #expect(model.focusedDay == day)
        }

        @Test func scrollingReachesTheViewsCompleteAndInOrder() async throws {
            let model = await AppModel.started()
            model.setViewMode(.week)
            let week = model.visibleDays
            let window = try await show(CalendarContentView(), model)
            defer { window.close() }
            try await post(.mayBegin, 0, 0, in: window)
            try await swipe(5, -40, times: 3, in: window)
            #expect(window.scrolls == [0, -40, -40, -40, 0])
            #expect(model.visibleDays == week)

            // A `.mayBegin` phase before a horizontal swipe must not emit scroll events.
            window.scrolls = []
            try await post(.mayBegin, 0, 0, in: window)
            try await swipe(-60, 5, times: 5, in: window)
            #expect(window.scrolls == [])
            #expect(model.visibleDays.lowerBound == week.upperBound)
        }

        @Test func aCardInFrontKeepsTheCalendarStill() async throws {
            let model = await AppModel.started()
            model.setViewMode(.day)
            let day = model.focusedDay
            let window = try await show(
                CalendarContentView()
                    .centerCard(isPresented: .constant(true)) { Text("Card").padding(80) }
                    .floatingHost(), model)
            defer { window.close() }
            try await swipe(-60, 0, times: 5, in: window)
            #expect(model.focusedDay == day)
        }

        @Test func pinchingMovesOneViewAtATime() async throws {
            let model = await AppModel.started()
            model.setViewMode(.week)
            let window = try await show(CalendarContentView(), model)
            defer { window.close() }
            try await pinch(0.1, times: 8, in: window)
            #expect(model.viewMode == .day)
            try await pinch(-0.1, times: 6, in: window)
            #expect(model.viewMode == .week)
            try await pinch(-0.1, times: 6, in: window)
            #expect(model.viewMode == .month)
            // Small pinch gestures below the threshold do not change the view mode.
            try await pinch(0.05, times: 3, in: window)
            #expect(model.viewMode == .month)
            #expect(model.pinch == 1)
        }

        private func show(_ view: some View, _ model: AppModel) async throws -> ScrollWindow {
            let host = NSHostingView(
                rootView: view.frame(width: Self.size.width, height: Self.size.height)
                    .dazeLook(model.appearance).environment(model))
            let window = ScrollWindow(
                contentRect: CGRect(origin: CGPoint(x: -20_000, y: -20_000), size: Self.size),
                styleMask: .borderless, backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.alphaValue = 0
            window.orderBack(nil)
            window.contentView = host
            host.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(300))
            return window
        }

        /// Dispatches a scroll-gesture sequence, invoking `check` before the `.ended` phase.
        private func swipe(
            _ x: Double, _ y: Double, times: Int, in window: ScrollWindow, check: () -> Void = {}
        ) async throws {
            try await post(.began, x, y, in: window)
            for _ in 1..<times { try await post(.changed, x, y, in: window) }
            // Pause before `.ended` so velocity decays to zero and only distance determines the turn.
            try await Task.sleep(for: .milliseconds(120))
            check()
            try await post(.ended, 0, 0, in: window)
            try await Task.sleep(for: .milliseconds(450))
        }

        private func post(
            _ phase: NSEvent.Phase, _ x: Double, _ y: Double, in window: ScrollWindow
        ) async throws {
            let event = try #require(
                CGEvent(
                    scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 2, wheel1: Int32(y),
                    wheel2: Int32(x), wheel3: 0))
            event.setIntegerValueField(.scrollWheelEventIsContinuous, value: 1)
            // Core Graphics uses raw integer phase values and stores the target window number in field 51.
            let numbers: [(NSEvent.Phase, Int64)] = [
                (.began, 1), (.changed, 2), (.ended, 4), (.mayBegin, 128),
            ]
            let number = try #require(numbers.first { $0.0 == phase }).1
            event.setIntegerValueField(.scrollWheelEventScrollPhase, value: number)
            event.timestamp = CGEventTimestamp(ProcessInfo.processInfo.systemUptime * 1e9)
            event.setIntegerValueField(
                try #require(CGEventField(rawValue: 51)), value: Int64(window.windowNumber))
            let placed = try #require(NSEvent(cgEvent: event))
            object_setClass(placed, PlacedEvent.self)
            NSApp.sendEvent(placed)
            try await Task.sleep(for: .milliseconds(16))
        }

        private func pinch(_ amount: Double, times: Int, in window: ScrollWindow) async throws {
            for step in 0...times {
                let event = try #require(CGEvent(source: nil))
                event.type = try #require(CGEventType(rawValue: 29))
                // Private CGEvent fields for magnification gestures: subtype (110), phase (132), window number (51), and delta (113).
                let phase: Int64 = step == 0 ? 1 : step == times ? 4 : 2
                for (field, value) in [(110, 8), (132, phase), (51, Int64(window.windowNumber))] {
                    event.setIntegerValueField(
                        try #require(CGEventField(rawValue: UInt32(field))), value: value)
                }
                event.setDoubleValueField(
                    try #require(CGEventField(rawValue: 113)), value: step == times ? 0 : amount)
                event.timestamp = CGEventTimestamp(ProcessInfo.processInfo.systemUptime * 1e9)
                let placed = try #require(NSEvent(cgEvent: event))
                object_setClass(placed, PlacedEvent.self)
                // Send directly to the window because `NSApp.sendEvent` drops synthetic gesture events.
                window.sendEvent(placed)
                try await Task.sleep(for: .milliseconds(16))
            }
            try await Task.sleep(for: .milliseconds(450))
        }

        private func scrollView(in view: NSView?) -> NSScrollView? {
            view as? NSScrollView ?? view?.subviews.lazy.compactMap { scrollView(in: $0) }.first
        }
    }

    /// Records vertical `scrollingDeltaY` values for scroll-wheel events delivered to the window.
    private final class ScrollWindow: NSWindow {
        var scrolls: [CGFloat] = []

        override func sendEvent(_ event: NSEvent) {
            if event.type == .scrollWheel { scrolls.append(event.scrollingDeltaY) }
            super.sendEvent(event)
        }
    }

    /// `NSEvent` subclass that reports the window center as `locationInWindow`, since synthetic
    /// `CGEvent`-backed events have no window location.
    private final class PlacedEvent: NSEvent {
        override var locationInWindow: NSPoint {
            NSPoint(x: (window?.frame.width ?? 0) / 2, y: (window?.frame.height ?? 0) / 2)
        }
    }
#endif
