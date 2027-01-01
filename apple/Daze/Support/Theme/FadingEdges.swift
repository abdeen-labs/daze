import SwiftUI

/// How strongly each edge of a scroll view fades, from 0 (nothing more in that direction) to 1.
nonisolated struct EdgeFade: Equatable, Sendable {
    /// Height of the faded strip at an edge.
    static let length: CGFloat = 20

    var top: CGFloat = 0
    var bottom: CGFloat = 0

    init() {}

    /// Each fade grows with the distance to its end, so an edge is crisp when the content stops
    /// there and nothing jumps as scrolling starts.
    init(offset: CGFloat, contentHeight: CGFloat, visibleHeight: CGFloat) {
        func strength(_ hidden: CGFloat) -> CGFloat { min(max(hidden / Self.length, 0), 1) }
        top = strength(offset)
        bottom = strength(contentHeight - visibleHeight - offset)
    }

    /// For rows that fill the view when it rests on a row boundary: nothing is cut off there, and
    /// both edges cut through a row in between.
    init(offset: CGFloat, rowHeight: CGFloat) {
        let past = offset - (offset / rowHeight).rounded(.down) * rowHeight
        let cut = min(past, rowHeight - past)
        self.init(offset: cut, contentHeight: 2 * cut, visibleHeight: 0)
    }

    init(_ geometry: ScrollGeometry) {
        let insets = geometry.contentInsets
        self.init(
            offset: geometry.contentOffset.y + insets.top, contentHeight: geometry.contentSize.height,
            visibleHeight: geometry.containerSize.height - insets.top - insets.bottom)
    }
}

extension View {
    /// Fades a vertical scroll view's content wherever more of it continues past an edge, so it is
    /// never cut off abruptly. Attach it directly to the scroll view, before any background, which
    /// must not fade. Lower `bottomLimit` while something at the bottom edge must stay crisp.
    func fadesScrollEdges(_ edges: VerticalEdge.Set = .all, bottomLimit: CGFloat = 1) -> some View {
        // Content also draws under the status bar and the home indicator. It ends at the keyboard.
        modifier(FadingEdges(edges: edges, bottomLimit: bottomLimit, outside: .all) { EdgeFade($0) })
    }

    /// Fades both edges of a scroll view of equal rows while they cut through one.
    func fadesRowEdges(rowHeight: CGFloat) -> some View {
        modifier(
            FadingEdges(edges: .all, outside: []) {
                EdgeFade(
                    offset: $0.contentOffset.y + $0.contentInsets.top, rowHeight: rowHeight)
            })
    }
}

private struct FadingEdges: ViewModifier {
    @State private var fade = EdgeFade()

    let edges: VerticalEdge.Set
    var bottomLimit: CGFloat = 1
    /// Safe areas the content draws into.
    let outside: Edge.Set
    let measure: (ScrollGeometry) -> EdgeFade

    func body(content: Content) -> some View {
        content
            .onScrollGeometryChange(for: EdgeFade.self, of: measure) { _, new in fade = new }
            .mask {
                VStack(spacing: 0) {
                    strip(edges.contains(.top) ? fade.top : 0, from: .top, to: .bottom)
                    Rectangle()
                    strip(
                        edges.contains(.bottom) ? min(fade.bottom, bottomLimit) : 0, from: .bottom,
                        to: .top)
                }
                .ignoresSafeArea(.container, edges: outside)
            }
    }

    private func strip(_ strength: CGFloat, from edge: UnitPoint, to inside: UnitPoint) -> some View {
        LinearGradient(
            colors: [.black.opacity(1 - strength), .black], startPoint: edge, endPoint: inside)
            .frame(height: EdgeFade.length)
    }
}
