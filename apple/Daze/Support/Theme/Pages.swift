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
    /// Index of the adjacent page revealed during an active swipe. An index rather than a side,
    /// because `page` changes first when a swipe turns it, and a side would then mean another page.
    fileprivate private(set) var neighbor: Int?
    /// True while a swipe holds the page away from its resting place.
    fileprivate var isSwiping: Bool { neighbor != nil }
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
            let revealed = pages > 0 ? page + 1 : pages < 0 ? page - 1 : neighbor
            if revealed != neighbor { neighbor = revealed }
        }
    }

    /// Resets active swipe offset and neighbor tracking after a gesture ends.
    func letGo() {
        movedAt = .now
        if swipe != 0 { swipe = 0 }
        if neighbor != nil { neighbor = nil }
    }

    func zoom(in isZoomingIn: Bool, at focus: UnitPoint) {
        self.isZoomingIn = isZoomingIn
        self.focus = focus
    }
}

// MARK: - Pages

extension EnvironmentValues {
    /// True only for the active page.
    @Entry var isCurrentPage = true
}

/// Displays the active calendar page alongside adjacent pages during swipes.
///
/// `content` receives the integer offset from the active page (`0` for current, `1` for next,
/// `-1` for previous) and must derive its days from that offset and value-typed inputs so
/// outgoing pages retain their content while animating off screen.
///
/// With `keepsNeighbors`, the pages on both sides are built ahead of time, while nothing moves, so a
/// swipe doesn't stall at its start to build the page it reveals.
struct Pages<Content: View>: View {
    @Environment(\.layoutDirection) private var layoutDirection
    /// Page that was current when the pages last came to rest.
    @State private var restingPage: Int?

    let travel: Travel
    var keepsNeighbors = false
    @ViewBuilder let content: (Int) -> Content

    var body: some View {
        PagesFrame(travel: travel) {
            ForEach(shown, id: \.self) { page in
                let offset = page - travel.page
                content(offset)
                    .environment(\.isCurrentPage, offset == 0)
                    .allowsHitTesting(offset == 0)
                    .accessibilityHidden(offset != 0)
                    // Its place in the strip, which only the strip's own movement changes.
                    .modifier(ShiftEffect(pages: layoutDirection.forward * CGFloat(page)))
                    .transition(StayTransition())
                    .layoutValue(key: PagesLayout.Page.self, value: page)
            }
        }
        .clipped()
        .task(id: travel.page) {
            guard keepsNeighbors else { return }
            // Wait out the page turn, and any swipe that has started since.
            repeat {
                try? await Task.sleep(for: .milliseconds(400))
                if Task.isCancelled { return }
            } while travel.isSwiping
            restingPage = travel.page
        }
    }

    private var shown: [Int] {
        (travel.page - 1...travel.page + 1).filter { page in
            // A page that is already built stays as long as it is next to the current one.
            page == travel.page || page == travel.neighbor
                || restingPage.map { abs(page - $0) <= 1 } == true
        }
    }
}

/// Observes per-frame `travel.swipe` updates without invalidating the enclosing page builders.
private struct PagesFrame<Content: View>: View {
    let travel: Travel
    @ViewBuilder let content: Content

    var body: some View {
        MovingPages(position: CGFloat(travel.page) + travel.swipe, content: content)
    }
}

/// Slides the whole strip of pages from a single animated `position`, so adjacent pages stay locked
/// together when a fast swipe ends.
///
/// Only this view reads the position. Passing it to the pages, as through the environment, would
/// make SwiftUI check every view in them on every frame.
private struct MovingPages<Content: View>: View, Animatable {
    @Environment(\.layoutDirection) private var layoutDirection

    /// Page index at the leading edge (fractional while animating or swiping).
    var position: CGFloat
    let content: Content

    var animatableData: CGFloat {
        get { position }
        set { position = newValue }
    }

    var body: some View {
        PagesLayout(position: position) { content }
            .modifier(ShiftEffect(pages: -layoutDirection.forward * position))
    }
}

/// Overlays mounted pages and interpolates container height between the two bracketing pages.
private nonisolated struct PagesLayout: Layout {
    struct Page: LayoutValueKey {
        static let defaultValue = 0
    }

    let position: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        func size(_ number: CGFloat) -> CGSize? {
            subviews.first { CGFloat($0[Page.self]) == number }?.sizeThatFits(proposal)
        }
        let (before, after) = (size(position.rounded(.down)), size(position.rounded(.up)))
        guard let from = before ?? after, let to = after ?? before else {
            return subviews.last?.sizeThatFits(proposal) ?? .zero
        }
        let share = position - position.rounded(.down)
        return CGSize(
            width: max(from.width, to.width),
            height: from.height + (to.height - from.height) * share)
    }

    func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) {
        for subview in subviews { subview.place(at: bounds.origin, proposal: proposal) }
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

private extension LayoutDirection {
    /// Side the next page is on. Effects are not mirrored in right-to-left layouts.
    var forward: CGFloat { self == .leftToRight ? 1 : -1 }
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
