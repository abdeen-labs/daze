import SwiftUI

#if os(macOS)
    import AppKit

    extension EnvironmentValues {
        /// How many layers of floating cards are below this view.
        @Entry var floatingLevel = 0
    }

    /// Marks where sideways swipes go to `swipe`, or to nothing when it is nil. SwiftUI has no
    /// gesture for scrolling, so `ScrollSwipes` reads the events and looks these views up.
    struct ScrollArea: NSViewRepresentable {
        let swipe: SwipeHandler?

        final class AreaView: NSView {
            var swipe: SwipeHandler?
            var level = 0

            /// The view only marks a place, so clicks go to what is around it.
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

    /// Reads scroll events before the views get them. Without this, a scroll view would take a
    /// whole gesture as soon as it begins.
    final class ScrollSwipes {
        static let shared = ScrollSwipes()

        private let areas = NSHashTable<ScrollArea.AreaView>.weakObjects()
        private var monitor: Any?
        private var swipe = ScrollSwipe()
        /// Where the current gesture started. Nil when it isn't in an area that takes swipes.
        private weak var area: ScrollArea.AreaView?
        private var held: [NSEvent] = []
        /// Timestamp of the last event that went back to the app after being held.
        private var releasedUntil = -TimeInterval.infinity

        func add(_ area: ScrollArea.AreaView) {
            areas.add(area)
            guard monitor == nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .scrollWheel) { event in
                MainActor.assumeIsolated { ScrollSwipes.shared.take(event) } ? nil : event
            }
        }

        func remove(_ area: ScrollArea.AreaView) { areas.remove(area) }

        /// Whether the event was used, so that no view should get it.
        func take(_ event: NSEvent) -> Bool {
            guard event.timestamp > releasedUntil else { return false }
            let movement = ScrollSwipe.Event(event)
            if [.touched, .wheel].contains(movement.phase), held.isEmpty { area = area(at: event) }
            // The area can go away during a gesture.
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

        /// Lets the views have the events on hold, followed by `event`. They go back to the front
        /// of the queue, because a view may read the rest of a gesture from there once it begins.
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
                // A card blocks what is behind it, but not the swipes inside it.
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
    /// Marks a floating card as being in front of `level` others, so that sideways swipes don't
    /// reach what is behind it. Touches on iPhone don't need this.
    func blocksSwipes(level: Int) -> some View {
        #if os(macOS)
            background { ScrollArea(swipe: nil) }.environment(\.floatingLevel, level)
        #else
            self
        #endif
    }
}
