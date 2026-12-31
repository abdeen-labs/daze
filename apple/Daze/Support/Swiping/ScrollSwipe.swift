#if os(macOS)
    import CoreGraphics
    import Foundation

    /// Classifies macOS trackpad scroll events as horizontal page swipes vs. normal scrolling
    /// and measures swipe distance and velocity. Once locked, a gesture retains its axis.
    nonisolated struct ScrollSwipe {
        /// Platform-independent representation of a trackpad or scroll-wheel event.
        struct Event {
            enum Phase {
                /// Initial trackpad contact (`mayBegin` / `began`).
                case touched
                case moved
                case lifted
                case canceled
                /// System-generated inertial scrolling after fingers lift.
                case momentum
                /// Discrete scroll-wheel tick without gesture phase boundaries.
                case wheel
            }

            var phase: Phase
            /// Scroll delta in points.
            var movement = CGSize.zero
            /// Event timestamp in seconds.
            var time: TimeInterval = 0
        }

        /// Routing decision for a scroll event.
        enum Verdict: Equatable {
            /// Buffer the event until gesture axis is determined.
            case hold
            /// Forward buffered and current events to the underlying scroll view.
            case scroll
            /// Consume and discard the event.
            case ignore
            case move(CGFloat)
            /// Ends the swipe with release velocity in points per second.
            case end(CGFloat)
            /// Discrete horizontal scroll-wheel step: `1` rightward or `-1` leftward.
            case step(Int)
        }

        private enum State {
            case undecided
            case scrolling
            case swiping
            case ended
        }

        /// Cumulative delta threshold (in points) required to lock the gesture axis.
        private static let clear: CGFloat = 3
        /// Trailing time window (in seconds) used to compute release velocity.
        private static let recent: TimeInterval = 0.08
        /// Minimum cooldown interval (in seconds) between discrete scroll-wheel page turns.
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

        /// Computes horizontal release velocity over the recent sample window; returns zero if
        /// fingers paused before lifting.
        private func speed(at end: TimeInterval) -> CGFloat {
            let recent = moves.filter { end - $0.time <= Self.recent }
            return recent.reduce(0) { $0 + $1.distance } / Self.recent
        }
    }
#endif
