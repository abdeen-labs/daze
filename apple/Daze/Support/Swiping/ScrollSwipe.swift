#if os(macOS)
    import CoreGraphics
    import Foundation

    /// Tells sideways swipes on a trackpad from scrolling, and measures them. A gesture keeps the
    /// direction it starts in.
    nonisolated struct ScrollSwipe {
        /// What an event from a trackpad or a mouse says.
        struct Event {
            enum Phase {
                /// Fingers rest on the trackpad.
                case touched
                case moved
                case lifted
                case canceled
                /// Movement the system adds after the fingers lift.
                case momentum
                /// A mouse wheel, which has no beginning or end.
                case wheel
            }

            var phase: Phase
            /// How far the content should move.
            var movement = CGSize.zero
            /// In seconds.
            var time: TimeInterval = 0
        }

        /// What to do with an event.
        enum Verdict: Equatable {
            /// Keep it until the direction is clear.
            case hold
            /// Let the view under the pointer scroll, starting with the events on hold.
            case scroll
            /// Nothing should react to it.
            case ignore
            case move(CGFloat)
            /// With the speed in points per second.
            case end(CGFloat)
            /// One step of a mouse wheel: 1 to the right, or -1 to the left.
            case step(Int)
        }

        private enum State {
            case undecided
            case scrolling
            case swiping
            case ended
        }

        /// Movement that makes the direction clear, in points.
        private static let clear: CGFloat = 3
        /// How far back the speed is measured, in seconds.
        private static let recent: TimeInterval = 0.08
        /// The least time between two pages turned by a wheel, in seconds.
        private static let betweenSteps: TimeInterval = 0.3

        private var state = State.scrolling
        private var total = CGSize.zero
        private var moves: [(time: TimeInterval, distance: CGFloat)] = []
        private var lastStep = -TimeInterval.infinity

        mutating func take(_ event: Event) -> Verdict {
            switch event.phase {
            case .touched:
                state = .undecided
                total = .zero
                moves = []
                return event.movement == .zero ? .hold : moved(event)
            case .moved:
                return moved(event)
            case .lifted, .canceled:
                guard state == .swiping else {
                    state = .scrolling
                    return .scroll
                }
                state = .ended
                return .end(event.phase == .lifted ? speed(at: event.time) : 0)
            case .momentum:
                return state == .ended ? .ignore : .scroll
            case .wheel:
                guard abs(event.movement.width) > abs(event.movement.height) else { return .scroll }
                guard event.time - lastStep >= Self.betweenSteps else { return .ignore }
                lastStep = event.time
                return .step(event.movement.width > 0 ? 1 : -1)
            }
        }

        private mutating func moved(_ event: Event) -> Verdict {
            switch state {
            case .scrolling, .ended: return .scroll
            case .swiping: return swiped(event.movement.width, at: event.time)
            case .undecided:
                total.width += event.movement.width
                total.height += event.movement.height
                guard abs(total.width) + abs(total.height) >= Self.clear else { return .hold }
                guard abs(total.width) > abs(total.height) else {
                    state = .scrolling
                    return .scroll
                }
                state = .swiping
                return swiped(total.width, at: event.time)
            }
        }

        private mutating func swiped(_ distance: CGFloat, at time: TimeInterval) -> Verdict {
            moves.append((time, distance))
            return .move(distance)
        }

        /// Zero when the fingers stopped before they lifted.
        private func speed(at end: TimeInterval) -> CGFloat {
            let recent = moves.filter { end - $0.time <= Self.recent }
            return recent.reduce(0) { $0 + $1.distance } / Self.recent
        }
    }
#endif
