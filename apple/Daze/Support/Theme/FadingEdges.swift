import SwiftUI

/// Edge fade strengths in `0...1` for the top and bottom of a scroll view.
nonisolated struct EdgeFade: Equatable, Sendable {
    /// Height of the edge fade gradient.
    static let length: CGFloat = 20

    var top: CGFloat = 0
    var bottom: CGFloat = 0

    init() {}

    /// Computes edge fade strengths linearly over `length` from the remaining overflow on each side.
    init(offset: CGFloat, contentHeight: CGFloat, visibleHeight: CGFloat) {
        func strength(_ hidden: CGFloat) -> CGFloat { min(max(hidden / Self.length, 0), 1) }
        top = strength(offset)
        bottom = strength(contentHeight - visibleHeight - offset)
    }

    /// Computes symmetric fade strengths for uniform-height rows based on offset from the nearest
    /// row boundary.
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
    /// Applies a mask fading vertical scroll edges when overflow content extends past them.
    ///
    /// Apply directly to the scroll view before any background modifier. Set `bottomLimit` below
    /// `1` to reduce bottom fading when bottom-edge content must remain unobstructed.
    func fadesScrollEdges(_ edges: VerticalEdge.Set = .all, bottomLimit: CGFloat = 1) -> some View {
        // Extend mask into container safe areas (status bar and home indicator) while keeping keyboard bounds.
        modifier(FadingEdges(edges: edges, bottomLimit: bottomLimit, outside: .all) { EdgeFade($0) })
    }

    /// Fades both vertical edges of a uniform-row scroll view whenever scroll offset sits between
    /// row boundaries.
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
    /// Container safe-area edges the mask extends into.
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
