#if os(macOS)
    import CoreGraphics
    import Foundation

    /// Measures how fast a trackpad swipe was moving when the fingers lifted.
    nonisolated struct ScrollSpeed {
        /// Trailing time window (in seconds) used to compute release velocity.
        private static let recent: TimeInterval = 0.08

        private var moves: [(time: TimeInterval, distance: CGFloat)] = []

        mutating func move(by distance: CGFloat, at time: TimeInterval) {
            moves.append((time, distance))
        }

        /// Points per second over the recent sample window; zero if the fingers paused before
        /// lifting.
        func lifted(at end: TimeInterval) -> CGFloat {
            let recent = moves.filter { end - $0.time <= Self.recent }
            return recent.reduce(0) { $0 + $1.distance } / Self.recent
        }
    }

    /// Turns the ticks of a horizontal scroll wheel into single page steps.
    nonisolated struct WheelSteps {
        /// Minimum interval (in seconds) between page turns.
        private static let betweenSteps: TimeInterval = 0.3

        private var lastStep = -TimeInterval.infinity

        /// Returns `1` rightward, `-1` leftward, or nil if this tick turns no page.
        mutating func step(_ distance: CGFloat, at time: TimeInterval) -> Int? {
            guard time - lastStep >= Self.betweenSteps else { return nil }
            lastStep = time
            return distance > 0 ? 1 : -1
        }
    }
#endif
