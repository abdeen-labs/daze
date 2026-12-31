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
    struct ScrollMeasureTests {
        @Test func theSpeedIsThatOfTheLastMoment() {
            var speed = ScrollSpeed()
            speed.move(by: -200, at: 0)
            for step in 1...4 { speed.move(by: -16, at: 1 + Double(step) * 0.02) }
            #expect(speed.lifted(at: 1.08) == -800)
            #expect(speed.lifted(at: 2) == 0)
        }

        @Test func aWheelTurnsOnePageAtATime() {
            var wheel = WheelSteps()
            #expect(wheel.step(-1, at: 5) == -1)
            #expect(wheel.step(-1, at: 5.1) == nil)
            #expect(wheel.step(1, at: 5.6) == 1)
        }
    }

    /// Serialized tests that post synthetic events to the shared app event queue.
    /// Swipes monopolize the queue until completion and would block clicks from concurrent tests.
    @Suite(.serialized) enum EventQueueTests {}

    extension EventQueueTests {
        /// Integration tests that put synthetic scroll and magnification `NSEvent`s in the event queue
        /// to verify how the calendar and its inner `NSScrollView` share them.
        @MainActor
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
                let still = try picture(of: window)

                try await swipe(-60, 1, times: 5, in: window) {
                    // The page tracks the gesture live before the swipe ends.
                    let moving = try picture(of: window)
                    #expect(moving != still)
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

            @Test func scrollingMovesTheHoursAndKeepsTheWeek() async throws {
                let model = await AppModel.started()
                model.setViewMode(.week)
                let week = model.visibleDays
                let window = try await show(CalendarContentView(), model)
                defer { window.close() }
                let hours = try #require(scrollView(in: window.contentView))
                let top = hours.contentView.bounds.minY
                // A gesture that starts vertically stays locked to scrolling even if it later drifts horizontally.
                try await post(.mayBegin, 0, 0, in: window)
                try await post(.began, 2, 40, in: window)
                for _ in 0..<3 { try await post(.changed, 5, 40, in: window) }
                for _ in 0..<5 { try await post(.changed, -60, 0, in: window) }
                try await post(.ended, 0, 0, in: window)
                try await Task.sleep(for: .milliseconds(450))
                #expect(hours.contentView.bounds.minY < top)
                #expect(model.visibleDays == week)
            }

            @Test func whatFollowsASwipeMovesNothing() async throws {
                let model = await AppModel.started()
                model.setViewMode(.day)
                let day = model.focusedDay
                let window = try await show(CalendarContentView(), model)
                defer { window.close() }
                let hours = try #require(scrollView(in: window.contentView))
                let top = hours.contentView.bounds.minY
                try await post(.mayBegin, 0, 0, in: window)
                try await swipe(-60, 5, times: 5, in: window)
                for momentum: Int64 in [1, 2, 2, 3] {
                    try await post([], -60, 12, momentum: momentum, in: window)
                }
                try await Task.sleep(for: .milliseconds(450))
                #expect(model.focusedDay == day + 1)
                #expect(hours.contentView.bounds.minY == top)
            }

            @Test func swipesOneAfterAnotherEachTurnAPage() async throws {
                let model = await AppModel.started()
                model.setViewMode(.day)
                let day = model.focusedDay
                let window = try await show(CalendarContentView(), model)
                defer { window.close() }
                for _ in 0..<3 {
                    try await post(.began, -60, 1, in: window)
                    for _ in 0..<4 { try await post(.changed, -60, 1, in: window) }
                    try await post(.ended, 0, 0, in: window)
                }
                #expect(model.focusedDay == day + 3)
            }

            @Test func aSidewaysWheelTurnsThePage() async throws {
                let model = await AppModel.started()
                model.setViewMode(.day)
                let day = model.focusedDay
                let window = try await show(CalendarContentView(), model)
                defer { window.close() }
                try await post([], -10, 0, in: window)
                #expect(model.focusedDay == day + 1)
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

            private func show(_ view: some View, _ model: AppModel) async throws -> NSWindow {
                let host = NSHostingView(
                    rootView: view.frame(width: Self.size.width, height: Self.size.height)
                        .dazeLook(model.appearance).environment(model))
                let window = PlacingWindow(
                    // Scroll views only respond to scroll events when hosted in an on-screen window.
                    contentRect: CGRect(origin: CGPoint(x: 100, y: 100), size: Self.size),
                    styleMask: .borderless, backing: .buffered, defer: false)
                window.isReleasedWhenClosed = false
                window.alphaValue = 0
                window.ignoresMouseEvents = true
                window.orderBack(nil)
                window.contentView = host
                host.layoutSubtreeIfNeeded()
                try await Task.sleep(for: .milliseconds(300))
                return window
            }

            /// Dispatches a scroll-gesture sequence, invoking `check` before the `.ended` phase.
            private func swipe(
                _ x: Double, _ y: Double, times: Int, in window: NSWindow,
                check: () throws -> Void = {}
            ) async throws {
                try await post(.began, x, y, in: window)
                for _ in 1..<times { try await post(.changed, x, y, in: window) }
                // Pause before `.ended` so velocity decays to zero and only distance determines whether the page turns.
                try await Task.sleep(for: .milliseconds(120))
                try check()
                try await post(.ended, 0, 0, in: window)
                try await Task.sleep(for: .milliseconds(450))
            }

            private func post(
                _ phase: NSEvent.Phase, _ x: Double, _ y: Double, momentum: Int64 = 0,
                in window: NSWindow
            ) async throws {
                let event = try #require(
                    CGEvent(
                        scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 2, wheel1: Int32(y),
                        wheel2: Int32(x), wheel3: 0))
                // Discrete mouse wheels have no gesture or momentum phase.
                let isWheel = phase == [] && momentum == 0
                event.setIntegerValueField(.scrollWheelEventIsContinuous, value: isWheel ? 0 : 1)
                // Core Graphics uses raw integer phase values and stores the target window number in field 51.
                let numbers: [(NSEvent.Phase, Int64)] = [
                    (.began, 1), (.changed, 2), (.ended, 4), (.mayBegin, 128), ([], 0),
                ]
                let number = try #require(numbers.first { $0.0 == phase }).1
                event.setIntegerValueField(.scrollWheelEventScrollPhase, value: number)
                event.setIntegerValueField(.scrollWheelEventMomentumPhase, value: momentum)
                event.timestamp = CGEventTimestamp(ProcessInfo.processInfo.systemUptime * 1e9)
                event.setIntegerValueField(
                    try #require(CGEventField(rawValue: 51)), value: Int64(window.windowNumber))
                let placed = try #require(NSEvent(cgEvent: event))
                // Gesture recognizers and scroll views consume subsequent gesture events from the queue.
                NSApp.postEvent(placed, atStart: false)
                try await Task.sleep(for: .milliseconds(16))
            }

            private func pinch(_ amount: Double, times: Int, in window: NSWindow) async throws {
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

            private func picture(of window: NSWindow) throws -> Data {
                let view = try #require(window.contentView)
                let image = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
                view.cacheDisplay(in: view.bounds, to: image)
                let png = try #require(image.representation(using: .png, properties: [:]))
                Attachment.record(png, named: "swipe.png")
                return png
            }

            private func scrollView(in view: NSView?) -> NSScrollView? {
                view as? NSScrollView ?? view?.subviews.lazy.compactMap { scrollView(in: $0) }.first
            }
        }
    }

    /// Rewrites incoming scroll events to target the window's center, since the event queue drops their location.
    private final class PlacingWindow: NSWindow {
        override func sendEvent(_ event: NSEvent) {
            if event.type == .scrollWheel { object_setClass(event, PlacedEvent.self) }
            super.sendEvent(event)
        }
    }

    /// `NSEvent` subclass that reports the window center as `locationInWindow`, since synthetic
    /// `CGEvent`-backed events have no window location.
    private final class PlacedEvent: NSEvent {
        override var locationInWindow: NSPoint {
            let window = window
            let size = MainActor.assumeIsolated { window?.frame.size ?? .zero }
            return NSPoint(x: size.width / 2, y: size.height / 2)
        }
    }
#endif
