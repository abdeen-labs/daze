import SwiftUI

/// Tracks recent calendar navigation state for page and zoom transitions. Child views read this
/// dynamically during transitions instead of capturing a direction value, because an outgoing
/// view retains the transition captured on its last update.
@Observable
final class Travel {
    /// Monotonic index of the active page; higher indices lie after lower ones.
    private(set) var page = 0
    /// Normalized horizontal swipe offset in page units (`1` equals a full page forward).
    fileprivate private(set) var swipe: CGFloat = 0
    /// Adjacent page revealed during an active swipe (`1` for next, `-1` for previous, `0` for
    /// none).
    fileprivate private(set) var neighbor = 0
    /// True when the last view-mode transition zoomed into fewer days.
    fileprivate private(set) var isZoomingIn = true
    /// Normalized anchor point of the narrower view within the wider view for zoom transitions.
    fileprivate private(set) var focus = UnitPoint.center

    @ObservationIgnored private var movedAt: ContinuousClock.Instant?

    /// Advances the active page index by `pages` (negative moves backward) and clears swipe state.
    func turnPage(by pages: Int) {
        page += pages
        letGo()
    }

    /// Updates live swipe displacement in page units during a horizontal gesture.
    func follow(_ pages: CGFloat) {
        var transaction = Transaction()
        if let movedAt, ContinuousClock.now - movedAt < .milliseconds(350) {
            // Use an interactive spring if the previous page-turn animation is still settling.
            transaction.animation = .interactiveSpring
        } else {
            // Track velocity so the post-release animation inherits the gesture's velocity.
            transaction.tracksVelocity = true
        }
        withTransaction(transaction) {
            swipe = pages
            let side = pages > 0 ? 1 : pages < 0 ? -1 : neighbor
            if side != neighbor { neighbor = side }
        }
    }

    /// Resets active swipe offset and neighbor tracking after a gesture ends.
    func letGo() {
        movedAt = .now
        if swipe != 0 { swipe = 0 }
        if neighbor != 0 { neighbor = 0 }
    }

    func zoom(in isZoomingIn: Bool, at focus: UnitPoint) {
        self.isZoomingIn = isZoomingIn
        self.focus = focus
    }
}

// MARK: - Pages

extension EnvironmentValues {
    /// False for adjacent peeking or off-center pages; true only for the active page.
    @Entry var isCurrentPage = true
    /// Continuous page index at the leading edge (fractional while animating or swiping).
    @Entry fileprivate var pagePosition: CGFloat = 0
}

/// Displays the active calendar page alongside adjacent pages during swipes or peeks.
///
/// `content` receives the integer offset from the active page (`0` for current, `1` for next,
/// `-1` for previous) and must derive its days from that offset and value-typed inputs so
/// outgoing pages retain their content while animating off screen.
struct Pages<Content: View>: View {
    let travel: Travel
    /// Trailing width reserved to preview the start of the next page.
    var peek: CGFloat = 0
    /// Invoked with the page offset when a peeking adjacent page is tapped.
    var open: ((Int) -> Void)?
    @ViewBuilder let content: (Int) -> Content

    var body: some View {
        PagesFrame(travel: travel, peek: peek) {
            ForEach(shown, id: \.self) { page in
                let offset = page - travel.page
                content(offset)
                    .environment(\.isCurrentPage, offset == 0)
                    .allowsHitTesting(offset == 0)
                    .accessibilityHidden(offset != 0)
                    .overlay {
                        if offset != 0, let open {
                            Color.clear.contentShape(.rect)
                                .onTapGesture { open(offset) }
                                .accessibilityHidden(true)
                        }
                    }
                    .modifier(PagePlace(page: page))
                    .transition(StayTransition())
                    .layoutValue(key: PagesLayout.Page.self, value: page)
            }
        }
        .clipped()
    }

    private var shown: [Int] {
        let first = min(0, travel.neighbor)
        // While peeking, also mount one extra trailing page so it enters smoothly during forward
        // swipes.
        let last = max(0, travel.neighbor) + (peek > 0 ? 1 : 0)
        return (first...last).map { travel.page + $0 }
    }
}

/// Observes per-frame `travel.swipe` updates without invalidating the enclosing page builders.
private struct PagesFrame<Content: View>: View {
    let travel: Travel
    let peek: CGFloat
    @ViewBuilder let content: Content

    var body: some View {
        MovingPages(position: CGFloat(travel.page) + travel.swipe, peek: peek, content: content)
    }
}

/// Drives all pages from a single animated `position` so adjacent pages stay locked together
/// without separating when a fast swipe ends.
private struct MovingPages<Content: View>: View, Animatable {
    var position: CGFloat
    let peek: CGFloat
    let content: Content

    var animatableData: CGFloat {
        get { position }
        set { position = newValue }
    }

    var body: some View {
        PagesLayout(position: position, peek: peek) { content }
            .environment(\.pagePosition, position)
    }
}

/// Overlays mounted pages and interpolates container height between the two bracketing pages.
private nonisolated struct PagesLayout: Layout {
    struct Page: LayoutValueKey {
        static let defaultValue = 0
    }

    let position: CGFloat
    let peek: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let page = pageProposal(proposal)
        func size(_ number: CGFloat) -> CGSize? {
            subviews.first { CGFloat($0[Page.self]) == number }?.sizeThatFits(page)
        }
        let (before, after) = (size(position.rounded(.down)), size(position.rounded(.up)))
        guard let from = before ?? after, let to = after ?? before else {
            return subviews.last?.sizeThatFits(page) ?? .zero
        }
        let share = position - position.rounded(.down)
        return CGSize(
            width: max(from.width, to.width) + peek,
            height: from.height + (to.height - from.height) * share)
    }

    func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) {
        let page = pageProposal(proposal)
        for subview in subviews { subview.place(at: bounds.origin, proposal: page) }
    }

    private func pageProposal(_ proposal: ProposedViewSize) -> ProposedViewSize {
        ProposedViewSize(width: proposal.width.map { max(0, $0 - peek) }, height: proposal.height)
    }
}

/// Translates a page horizontally based on its distance from the current `pagePosition`.
private struct PagePlace: ViewModifier {
    @Environment(\.pagePosition) private var position
    @Environment(\.layoutDirection) private var layoutDirection

    let page: Int

    func body(content: Content) -> some View {
        let distance = CGFloat(page) - position
        content.modifier(
            ShiftEffect(pages: layoutDirection == .leftToRight ? distance : -distance))
    }
}

/// Identity transition that keeps a removed page mounted until the enclosing page animation
/// completes.
private struct StayTransition: Transition {
    func body(content: Content, phase: TransitionPhase) -> some View {
        content.modifier(StayEffect(progress: phase.isIdentity ? 0 : 1))
    }
}

private nonisolated struct StayEffect: GeometryEffect {
    var progress: CGFloat

    var animatableData: CGFloat {
        get { progress }
        set { progress = newValue }
    }

    func effectValue(size: CGSize) -> ProjectionTransform { ProjectionTransform() }
}

/// Translates a view horizontally by `pages` multiples of its width.
private nonisolated struct ShiftEffect: GeometryEffect {
    let pages: CGFloat

    func effectValue(size: CGSize) -> ProjectionTransform {
        ProjectionTransform(CGAffineTransform(translationX: pages * size.width, y: 0))
    }
}

// MARK: - Zooming between views

/// Scale-and-fade transition between wider and narrower calendar views anchored on their shared
/// days.
struct ZoomTransition: Transition {
    let travel: Travel

    func body(content: Content, phase: TransitionPhase) -> some View {
        content.modifier(ZoomMovement(travel: travel, phase: phase))
    }
}

private struct ZoomMovement: ViewModifier {
    let travel: Travel
    let phase: TransitionPhase

    func body(content: Content) -> some View {
        // When zooming in, both views scale up (outgoing past 1.0, incoming up to 1.0);
        // when zooming out, both scale down.
        let isPastSize = (phase == .didDisappear) == travel.isZoomingIn
        let scale = phase.isIdentity ? 1 : isPastSize ? 1.12 : 0.92
        content
            .modifier(Zoomed(scale: scale, anchor: travel.focus))
            .opacity(phase.isIdentity ? 1 : 0)
    }
}
