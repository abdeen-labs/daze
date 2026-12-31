import SwiftUI

#if os(macOS)
    import AppKit

    extension EnvironmentValues {
        /// Nesting depth of floating overlays below this view, used to block swipes behind
        /// overlays.
        @Entry var floatingLevel = 0
    }

    /// Registers a hit-test region that routes horizontal trackpad swipes to `swipe` (or blocks
    /// them when nil). Because SwiftUI lacks a scroll-wheel gesture, `ScrollSwipes` monitors
    /// `NSEvent` directly and resolves registered areas.
    struct ScrollArea: NSViewRepresentable {
        let swipe: SwipeHandler?

        final class AreaView: NSView {
            var swipe: SwipeHandler?
            var level = 0

            /// Transparent to pointer hit-testing so clicks pass through to underlying views.
            override func hitTest(_ point: NSPoint) -> NSView? { nil }

            override func viewDidMoveToWindow() {
                super.viewDidMoveToWindow()
                if window == nil {
                    ScrollSwipes.shared.remove(self)
                } else {
                    ScrollSwipes.shared.add(self)
                }
            }
        }

        func makeNSView(context: Context) -> AreaView { AreaView() }

        func updateNSView(_ view: AreaView, context: Context) {
            view.swipe = swipe
            view.level = context.environment.floatingLevel
        }
    }

    /// Intercepts macOS scroll-wheel events via a local monitor before `NSScrollView` claims
    /// the gesture on initial touch.
    final class ScrollSwipes {
        static let shared = ScrollSwipes()

        private let areas = NSHashTable<ScrollArea.AreaView>.weakObjects()
        private var monitor: Any?
        private var swipe = ScrollSwipe()
        /// Target area where the active gesture began, or nil if outside any enabled swipe area.
        private weak var area: ScrollArea.AreaView?
        private var held: [NSEvent] = []
        /// Timestamp of the most recent re-posted event so the monitor ignores replayed events.
        private var releasedUntil = -TimeInterval.infinity

        func add(_ area: ScrollArea.AreaView) {
            areas.add(area)
            guard monitor == nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .scrollWheel) { event in
                MainActor.assumeIsolated { ScrollSwipes.shared.take(event) } ? nil : event
            }
        }

        func remove(_ area: ScrollArea.AreaView) { areas.remove(area) }

        /// Processes a scroll-wheel event, returning true if consumed (suppressing delivery to views).
        func take(_ event: NSEvent) -> Bool {
            guard event.timestamp > releasedUntil else { return false }
            let movement = ScrollSwipe.Event(event)
            if [.touched, .wheel].contains(movement.phase), held.isEmpty { area = area(at: event) }
            // The target area may be removed from the window mid-gesture.
            guard let handler = area?.swipe else { return release(with: event) }
            switch swipe.take(movement) {
            case .hold: held.append(event)
            case .scroll: return release(with: event)
            case .ignore: break
            case .move(let distance):
                held = []
                handler.moved(distance)
            case .end(let speed): handler.ended(speed)
            case .step(let step): handler.stepped(step)
            }
            return true
        }

        /// Releases buffered events followed by `event` back to the front of the AppKit event
        /// queue so `NSScrollView` can read the full gesture sequence from the start.
        private func release(with event: NSEvent) -> Bool {
            guard !held.isEmpty else { return false }
            releasedUntil = event.timestamp
            for event in (held + [event]).reversed() { NSApp.postEvent(event, atStart: true) }
            held = []
            return true
        }

        private func area(at event: NSEvent) -> ScrollArea.AreaView? {
            let top = areas.allObjects
                .filter { area in
                    area.window != nil && area.window === event.window
                        && area.bounds.contains(area.convert(event.locationInWindow, from: nil))
                }
                // Prefer higher floating overlay levels; at the same level, active swipe handlers
                // beat blockers.
                .max { ($0.level, $0.swipe == nil ? 0 : 1) < ($1.level, $1.swipe == nil ? 0 : 1) }
            return top?.swipe?.isEnabled() == true ? top : nil
        }
    }

    extension ScrollSwipe.Event {
        fileprivate init(_ event: NSEvent) {
            let phase: Phase =
                if event.momentumPhase != [] {
                    .momentum
                } else if !event.phase.isDisjoint(with: [.mayBegin, .began]) {
                    .touched
                } else if event.phase.contains(.cancelled) {
                    .canceled
                } else if event.phase.contains(.ended) {
                    .lifted
                } else if event.phase == [] {
                    .wheel
                } else {
                    .moved
                }
            self.init(
                phase: phase,
                movement: CGSize(width: event.scrollingDeltaX, height: event.scrollingDeltaY),
                time: event.timestamp)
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
