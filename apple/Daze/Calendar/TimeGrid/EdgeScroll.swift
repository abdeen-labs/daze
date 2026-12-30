import CoreGraphics

/// Auto-scrolling when dragging near the top or bottom edge of the visible time grid.
/// Heights are measured from the top of the grid.
nonisolated struct EdgeScroll: Equatable, Sendable {
    /// Distance from an edge where auto-scrolling starts; speed increases closer to the edge.
    static let zone: CGFloat = 64
    /// Maximum scroll speed in points per second at or beyond the edge.
    static let topSpeed: CGFloat = 400
    /// Minimum movement toward an edge before auto-scrolling starts.
    static let slack: CGFloat = 10

    /// The part of the grid on screen.
    var visible: Range<CGFloat> = 0..<0
    var contentHeight: CGFloat = 0

    /// Where the finger is and where it took hold, from the top of the visible part. Nil while
    /// nothing is held.
    private var finger: CGPoint?
    private var grabbed: CGFloat = 0

    init(visible: Range<CGFloat> = 0..<0, contentHeight: CGFloat = 0) {
        self.visible = visible
        self.contentHeight = contentHeight
    }

    mutating func take(at location: CGPoint) {
        move(to: location)
        grabbed = location.y - visible.lowerBound
    }

    mutating func move(to location: CGPoint) {
        finger = CGPoint(x: location.x, y: location.y - visible.lowerBound)
    }

    mutating func letGo() { finger = nil }

    /// Scrolls for this long. Returns the place in the grid that is then under the finger, or
    /// nil when nothing moves.
    mutating func advance(seconds: Double) -> CGPoint? {
        guard let finger else { return nil }
        let height = visible.upperBound - visible.lowerBound
        let end = max(0, contentHeight - height)
        let top = min(max(visible.lowerBound + speed(at: finger.y) * seconds, 0), end)
        guard top != visible.lowerBound else { return nil }
        visible = top..<top + height
        return CGPoint(x: finger.x, y: finger.y + top)
    }

    /// Points in a second, down the day when positive.
    private func speed(at y: CGFloat) -> CGFloat {
        let height = visible.upperBound - visible.lowerBound
        // On a short screen the two zones leave room between them.
        let zone = min(Self.zone, height / 4)
        guard zone > 0 else { return 0 }
        if y < zone, y < grabbed - Self.slack {
            return -min((zone - y) / zone, 1) * Self.topSpeed
        }
        if y > height - zone, y > grabbed + Self.slack {
            return min((y - (height - zone)) / zone, 1) * Self.topSpeed
        }
        return 0
    }
}
