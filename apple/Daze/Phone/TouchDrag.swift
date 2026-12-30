#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// A finger that rests for a moment and then drags. Until then it scrolls or taps, which
    /// SwiftUI's own gestures can't promise inside a scroll view.
    struct TouchDrag: UIGestureRecognizerRepresentable {
        enum Outcome {
            case finished
            /// The system took the touch away, as for a call.
            case interrupted
        }

        /// How long a finger rests on an event or on empty space before it takes hold.
        static let hold: TimeInterval = 0.35

        let minimumDuration: TimeInterval
        var space: NamedCoordinateSpace = .timeGrid
        let began: (CGPoint) -> Void
        let moved: (CGPoint) -> Void
        let ended: (Outcome) -> Void

        func makeUIGestureRecognizer(context: Context) -> UILongPressGestureRecognizer {
            let recognizer = UILongPressGestureRecognizer()
            recognizer.minimumPressDuration = minimumDuration
            return recognizer
        }

        func handleUIGestureRecognizerAction(
            _ recognizer: UILongPressGestureRecognizer, context: Context
        ) {
            let location = context.converter.location(in: space)
            switch recognizer.state {
            case .began: began(location)
            case .changed: moved(location)
            case .ended: ended(.finished)
            case .cancelled, .failed: ended(.interrupted)
            default: break
            }
        }
    }

    /// Holding this view in the all-day row and then dragging moves an event by whole days, or
    /// makes one.
    private struct AllDayTouchDrag: ViewModifier {
        @Environment(AppModel.self) private var model
        @Environment(GridDragSession.self) private var session
        @State private var start: CGPoint?
        /// Goes up each time something was taken hold of, for the tap that is felt.
        @State private var grips = 0

        /// Nil makes a new event.
        let occurrence: OccurrenceView?
        let isEnabled: Bool

        func body(content: Content) -> some View {
            content
                .gesture(
                    TouchDrag(minimumDuration: TouchDrag.hold, space: .allDaySection) { location in
                        guard isEnabled else { return }
                        start = location
                        grips += 1
                        move(to: location)
                    } moved: {
                        move(to: $0)
                    } ended: { outcome in
                        guard start != nil else { return }
                        start = nil
                        switch outcome {
                        case .finished: session.end(in: model)
                        case .interrupted: session.gestureStopped(session.gestureCount)
                        }
                    }
                )
                .sensoryFeedback(.impact, trigger: grips)
                .sensoryFeedback(trigger: start == nil ? nil : session.dayDrag?.days) { old, new in
                    old != nil && new != nil ? .selection : nil
                }
        }

        private func move(to location: CGPoint) {
            guard let start else { return }
            session.updateDays(occurrence, from: start, to: location, in: model)
        }
    }

    extension View {
        /// Lets a finger move an event by whole days, or, with no event, make one on the days it
        /// goes across.
        func touchDragsDays(of occurrence: OccurrenceView?, isEnabled: Bool = true) -> some View {
            modifier(AllDayTouchDrag(occurrence: occurrence, isEnabled: isEnabled))
        }
    }
#endif
