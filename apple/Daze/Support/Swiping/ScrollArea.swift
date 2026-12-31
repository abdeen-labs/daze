import SwiftUI

#if os(macOS)
    import AppKit

    extension EnvironmentValues {
        /// Nesting depth of floating overlays below this view, used to block swipes behind
        /// overlays.
        @Entry var floatingLevel = 0
    }

    /// Marks a region whose horizontal scrolling goes to `swipe` (or nowhere when nil).
    /// SwiftUI has no scroll gesture, so the region registers with its window's
    /// `SwipeResponder`, which receives the events.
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

    /// Receives the horizontal scrolling that no view in its window uses, and passes it to the
    /// `ScrollArea` under the pointer.
    ///
    /// It sits in the responder chain right after the window. A scroll view offers a gesture
    /// that starts sideways to the chain when a responder asks for it, so vertical scrolling
    /// never comes here and needs no special handling. Mouse wheels need
    /// `passesSidewaysWheel()` inside the scroll view.
    final class SwipeResponder: NSResponder {
        /// How often a swipe in progress checks that its window is still there, in seconds.
        private static let checkInterval: TimeInterval = 1

        private weak var window: NSWindow?
        private let areas = NSHashTable<ScrollArea.AreaView>.weakObjects()
        private var wheel = WheelSteps()
        /// True once the direction of the current gesture is known.
        private var isDecided = true

        /// Returns the responder of `window`, inserting one if it has none.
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

        /// Leaves the responder chain along with the last area, because the chain doesn't keep
        /// its responders alive.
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

        /// Follows the fingers from `first` until they lift, as scroll views do: by taking the
        /// rest of the gesture's events from the window. The run loop keeps running meanwhile,
        /// so the views redraw.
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
                    // A window that closed mid-swipe gets no more events.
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
        /// Lets sideways mouse wheels over this view reach `swipesPages` from inside a vertical
        /// scroll view, which otherwise drops them. A horizontal scroll view with nothing to
        /// scroll passes them on.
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
