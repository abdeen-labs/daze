import SwiftUI

/// How a calendar last moved. The views below read it while they move instead of storing a
/// direction, because a view that leaves keeps the transition from its last update.
@Observable
final class Travel {
    /// The page on screen. Later pages have higher numbers, so a page knows which side it is on.
    private(set) var page = 0
    /// How far a swipe has moved the pages: 1 is the whole way to the next page.
    fileprivate private(set) var swipe: CGFloat = 0
    /// Which page a swipe is showing beside the current one: 1 for the next, -1 for the previous.
    fileprivate private(set) var neighbor = 0
    /// Whether the last change of view was to fewer days.
    fileprivate private(set) var isZoomingIn = true
    /// Where the view with fewer days is within the other one.
    fileprivate private(set) var focus = UnitPoint.center

    @ObservationIgnored private var movedAt: ContinuousClock.Instant?

    /// Moves to a page after this one, or before it when `pages` is negative.
    func turnPage(by pages: Int) {
        page += pages
        letGo()
    }

    /// Moves the pages with the fingers.
    func follow(_ pages: CGFloat) {
        var transaction = Transaction()
        if let movedAt, ContinuousClock.now - movedAt < .milliseconds(350) {
            // The last page is still moving, so catch up with the fingers instead of jumping.
            transaction.animation = .interactiveSpring
        } else {
            // Lets the animation after the swipe continue at the speed of the fingers.
            transaction.tracksVelocity = true
        }
        withTransaction(transaction) {
            swipe = pages
            let side = pages > 0 ? 1 : pages < 0 ? -1 : neighbor
            if side != neighbor { neighbor = side }
        }
    }

    /// Puts the current page back where it belongs after a swipe.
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
    /// False in a page that is only partly on screen beside the current one.
    @Entry var isCurrentPage = true
    /// Which page is at the leading edge, with a fraction while pages move.
    @Entry fileprivate var pagePosition: CGFloat = 0
}

/// Shows one page of a calendar at a time, and the one beside it while a swipe moves them.
///
/// `content` gets the distance from the current page: 0, 1 for the next, or -1 for the previous.
/// It must work out its days from that and from values, because a page stays on screen while it
/// leaves.
struct Pages<Content: View>: View {
    let travel: Travel
    /// Width at the trailing edge that always shows the start of the next page.
    var peek: CGFloat = 0
    /// Called when a page beside the current one is tapped.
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
        // On the way to the next page, the start of the one after it comes into view.
        let last = max(0, travel.neighbor) + (peek > 0 ? 1 : 0)
        return (first...last).map { travel.page + $0 }
    }
}

/// Reads the position of a swipe, which changes on every frame, without rebuilding the pages.
private struct PagesFrame<Content: View>: View {
    let travel: Travel
    let peek: CGFloat
    @ViewBuilder let content: Content

    var body: some View {
        MovingPages(position: CGFloat(travel.page) + travel.swipe, peek: peek, content: content)
    }
}

/// Moves all pages by one animated position. If each page had an animation of its own, they
/// would come apart when a swipe ends at speed.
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

/// Stacks the pages. Between two pages, the height is between theirs.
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

/// Puts a page where it belongs beside the others.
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

/// Changes nothing, but keeps a page until the animation that moves it away is over.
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

/// Moves a view sideways by a multiple of its own width.
private nonisolated struct ShiftEffect: GeometryEffect {
    let pages: CGFloat

    func effectValue(size: CGSize) -> ProjectionTransform {
        ProjectionTransform(CGAffineTransform(translationX: pages * size.width, y: 0))
    }
}

// MARK: - Zooming between views

/// Zooms between a view of many days and one of fewer, around the days they share.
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
        // Zooming in, both views grow: the old one past its size, and the new one up to it.
        // Zooming out, both shrink.
        let isPastSize = (phase == .didDisappear) == travel.isZoomingIn
        let scale = phase.isIdentity ? 1 : isPastSize ? 1.12 : 0.92
        content
            .modifier(Zoomed(scale: scale, anchor: travel.focus))
            .opacity(phase.isIdentity ? 1 : 0)
    }
}
