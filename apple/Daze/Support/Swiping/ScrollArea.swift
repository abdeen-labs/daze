import SwiftUI

#if os(macOS)
    import AppKit

    extension EnvironmentValues {
        /// Nesting depth of floating overlays below this view, used to block swipes behind
        /// overlays.
        @Entry var floatingLevel = 0
    }

    /// Registers a hit-test region that routes horizontal trackpad swipes to `swipe` (or blocks
    /// them when nil). Because SwiftUI lacks a scroll-wheel gesture, the region registers with its
    /// window's `SwipeResponder`.
    struct ScrollArea: NSViewRepresentable {
        let swipe: SwipeHandler?

        final class AreaView: NSView {
            var swipe: SwipeHandler?
            var level = 0
            private var responder: SwipeResponder?

            /// Transparent to pointer hit-testing so clicks pass through to underlying views.
            override func hitTest(_ point: NSPoint) -> NSView? { nil }

            override func viewWillMove(toWindow newWindow: NSWindow?) {
                super.viewWillMove(toWindow: newWindow)
                responder?.remove(self)
                responder = newWindow.map(SwipeResponder.of)
                responder?.add(self)
            }
        }

        func makeNSView(context: Context) -> AreaView { AreaView() }

        func updateNSView(_ view: AreaView, context: Context) {
            view.swipe = swipe
            view.level = context.environment.floatingLevel
        }
    }

    /// Window-level `NSResponder` that handles unclaimed horizontal scroll events and forwards them
    /// to the frontmost `ScrollArea` under the pointer.
    ///
    /// Inserted immediately after `NSWindow` in the responder chain. Because it opts into
    /// horizontal forwarded scroll events, `NSScrollView` forwards horizontal gestures directly
    /// while keeping vertical scrolling intact. Discrete horizontal mouse wheels inside a vertical
    /// scroll view require `passesSidewaysWheel()`.
    final class SwipeResponder: NSResponder {
        /// Timeout interval (in seconds) for checking window visibility during event tracking.
        private static let checkInterval: TimeInterval = 1

        private weak var window: NSWindow?
        private let areas = NSHashTable<ScrollArea.AreaView>.weakObjects()
        private var wheel = WheelSteps()
        /// True once the active gesture's axis has been determined.
        private var isDecided = true

        /// Returns the `SwipeResponder` attached to `window`, inserting one if needed.
        static func of(_ window: NSWindow) -> SwipeResponder {
            var next = window.nextResponder
            while let responder = next {
                if let found = responder as? SwipeResponder { return found }
                next = responder.nextResponder
            }
            let new = SwipeResponder()
            new.window = window
            new.nextResponder = window.nextResponder
            window.nextResponder = new
            return new
        }

        func add(_ area: ScrollArea.AreaView) { areas.add(area) }

        /// Detaches from the responder chain once the last `ScrollArea` unregisters (the responder
        /// chain does not retain responders).
        func remove(_ area: ScrollArea.AreaView) {
            areas.remove(area)
            guard areas.allObjects.isEmpty else { return }
            var previous: NSResponder? = window
            while let responder = previous, responder.nextResponder !== self {
                previous = responder.nextResponder
            }
            previous?.nextResponder = nextResponder
        }

        override func wantsForwardedScrollEvents(for axis: NSEvent.GestureAxis) -> Bool {
            axis == .horizontal || super.wantsForwardedScrollEvents(for: axis)
        }

        override func scrollWheel(with event: NSEvent) {
            let (x, y) = (event.scrollingDeltaX, event.scrollingDeltaY)
            if event.phase.contains(.began) { isDecided = false }
            let isWheel = event.phase.isEmpty && event.momentumPhase.isEmpty
            guard isWheel || !isDecided, x != 0 || y != 0 else { return }
            isDecided = true
            guard abs(x) > abs(y), let swipe = swipe(at: event) else {
                return super.scrollWheel(with: event)
            }
            if !isWheel {
                follow(swipe, from: event)
            } else if let step = wheel.step(x, at: event.timestamp) {
                swipe.stepped(step)
            }
        }

        /// Tracks a horizontal trackpad swipe from `first` until release using a window
        /// event-tracking loop so views continue redrawing on the run loop.
        private func follow(_ swipe: SwipeHandler, from first: NSEvent) {
            var speed = ScrollSpeed()
            func move(_ event: NSEvent) {
                speed.move(by: event.scrollingDeltaX, at: event.timestamp)
                swipe.moved(event.scrollingDeltaX)
            }
            move(first)
            guard let window = first.window else { return swipe.ended(0) }
            window.trackEvents(
                matching: .scrollWheel, timeout: Self.checkInterval, mode: .eventTracking
            ) { event, stop in
                guard let event else {
                    // End the swipe if the window closes mid-gesture and stops delivering events.
                    if !window.isVisible {
                        swipe.ended(0)
                        stop.pointee = true
                    }
                    return
                }
                if event.phase.contains(.changed) { return move(event) }
                swipe.ended(event.phase.contains(.ended) ? speed.lifted(at: event.timestamp) : 0)
                stop.pointee = true
            }
        }

        /// Returns the enabled handler of the frontmost area under the pointer.
        private func swipe(at event: NSEvent) -> SwipeHandler? {
            let top = areas.allObjects
                .filter { $0.bounds.contains($0.convert(event.locationInWindow, from: nil)) }
                // Prefer higher floating overlay levels; at the same level, active swipe handlers
                // beat blockers.
                .max { ($0.level, $0.swipe == nil ? 0 : 1) < ($1.level, $1.swipe == nil ? 0 : 1) }
            guard let swipe = top?.swipe, swipe.isEnabled() else { return nil }
            return swipe
        }
    }

    extension View {
        /// Allows discrete horizontal mouse-wheel events to forward through an enclosing vertical
        /// scroll view to `swipesPages` by wrapping content in a non-scrollable horizontal scroll
        /// view.
        func passesSidewaysWheel() -> some View {
            ScrollView(.horizontal) { containerRelativeFrame(.horizontal) }
                .scrollIndicators(.never)
        }
    }
#endif

extension View {
    /// Registers a macOS swipe blocker at floating overlay depth `level` so horizontal swipes
    /// over a floating card do not pass through to underlying views. No-op on iOS.
    func blocksSwipes(level: Int) -> some View {
        #if os(macOS)
            background { ScrollArea(swipe: nil) }.environment(\.floatingLevel, level)
        #else
            self
        #endif
    }
}
