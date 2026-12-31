import SwiftUI

/// Tracks horizontal swipe displacement and determines whether release should commit a page turn.
nonisolated struct PageSwipe: Equatable, Sendable {
    /// Absolute displacement threshold (in points) that commits a page turn regardless of page width.
    private static let farEnough: CGFloat = 200
    /// Momentum projection duration (in seconds) applied to release velocity.
    private static let glide: CGFloat = 0.2

    let width: CGFloat
    /// Displacement toward the next page in points, clamped to one page width per swipe.
    private(set) var distance: CGFloat = 0

    init(width: CGFloat) { self.width = max(width, 1) }

    var pages: CGFloat { distance / width }

    mutating func move(by points: CGFloat) {
        distance = min(max(distance + points, -width), width)
    }

    /// Returns the page delta on release: `1` for next, `-1` for previous, or `0` to stay.
    /// `speed` is the release velocity in points per second toward the next page.
    func turn(at speed: CGFloat) -> Int {
        let end = distance + speed * Self.glide
        // A flick back toward the origin must not overshoot into the opposite neighbor page.
        guard abs(end) >= min(width / 2, Self.farEnough), end * distance > 0 else { return 0 }
        return end > 0 ? 1 : -1
    }
}

extension View {
    /// Enables horizontal page swiping for `travel` (two-finger trackpad scroll on macOS or
    /// single-finger pan on iOS).
    ///
    /// - Parameters:
    ///   - margin: Non-page horizontal inset excluded from page width calculations.
    ///   - isEnabled: Evaluated when a swipe gesture starts.
    ///   - began: Invoked once the gesture commits to horizontal movement.
    ///   - turn: Advances `travel` by `1` (next page) or `-1` (previous page).
    func swipesPages(
        of travel: Travel, margin: CGFloat = 0, isEnabled: @escaping () -> Bool = { true },
        began: @escaping () -> Void = {}, turn: @escaping (Int) -> Void
    ) -> some View {
        modifier(
            PageSwiping(
                travel: travel, margin: margin, isEnabled: isEnabled, began: began, turn: turn))
    }
}

private struct PageSwiping: ViewModifier {
    @Environment(\.layoutDirection) private var layoutDirection
    @State private var width: CGFloat = 0
    @State private var swipe: PageSwipe?

    let travel: Travel
    let margin: CGFloat
    let isEnabled: () -> Bool
    let began: () -> Void
    let turn: (Int) -> Void

    func body(content: Content) -> some View {
        content
            .onGeometryChange(for: CGFloat.self, of: \.size.width) { width = $0 }
            #if os(macOS)
                .background { ScrollArea(swipe: handler) }
            #else
                .gesture(SwipePan(handler: handler))
            #endif
            .onDisappear {
                guard swipe != nil else { return }
                swipe = nil
                travel.letGo()
            }
    }

    private var handler: SwipeHandler {
        SwipeHandler(
            isEnabled: isEnabled,
            moved: { points in
                if swipe == nil { began() }
                var swipe = swipe ?? PageSwipe(width: width - margin)
                swipe.move(by: points * forward)
                self.swipe = swipe
                travel.follow(swipe.pages)
            },
            ended: { speed in
                let pages = swipe?.turn(at: speed * forward) ?? 0
                swipe = nil
                Theme.Motion.run(Theme.Motion.page) {
                    if pages != 0 { turn(pages) }
                    travel.letGo()
                }
            },
            stepped: { step in
                began()
                turn(step * Int(forward))
            })
    }

    /// Sign multiplier mapping content translation to page direction (reversed in right-to-left
    /// layouts).
    private var forward: CGFloat { layoutDirection == .leftToRight ? -1 : 1 }
}

/// Callbacks for horizontal swipe events; positive distances and velocities move content rightward.
struct SwipeHandler {
    var isEnabled: () -> Bool
    var moved: (CGFloat) -> Void
    /// Invoked on release with horizontal velocity in points per second.
    var ended: (CGFloat) -> Void
    /// Discrete horizontal scroll-wheel step: `1` rightward or `-1` leftward.
    var stepped: (Int) -> Void
}

#if os(iOS)
    /// Horizontal pan gesture recognizer for touch and trackpad scrolling that defers
    /// non-horizontal gestures to underlying views.
    struct SwipePan: UIGestureRecognizerRepresentable {
        final class Coordinator: NSObject, UIGestureRecognizerDelegate {
            var handler: SwipeHandler?
            var last: CGFloat = 0

            func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
                SidewaysSwipe.isSideways(recognizer) && handler?.isEnabled() == true
            }

            /// Requires enclosing scroll views to wait until horizontal-direction disambiguation
            /// fails.
            func gestureRecognizer(
                _ recognizer: UIGestureRecognizer,
                shouldBeRequiredToFailBy other: UIGestureRecognizer
            ) -> Bool {
                other is UIPanGestureRecognizer && other.view is UIScrollView
            }
        }

        let handler: SwipeHandler

        func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator { Coordinator() }

        func makeUIGestureRecognizer(context: Context) -> UIPanGestureRecognizer {
            let recognizer = UIPanGestureRecognizer()
            recognizer.maximumNumberOfTouches = 1
            recognizer.allowedScrollTypesMask = .continuous
            recognizer.delegate = context.coordinator
            context.coordinator.handler = handler
            return recognizer
        }

        func updateUIGestureRecognizer(_ recognizer: UIPanGestureRecognizer, context: Context) {
            context.coordinator.handler = handler
        }

        func handleUIGestureRecognizerAction(
            _ recognizer: UIPanGestureRecognizer, context: Context
        ) {
            let coordinator = context.coordinator
            let x = recognizer.translation(in: recognizer.view).x
            switch recognizer.state {
            case .began:
                // Anchor at the recognition point so the page does not jump by the initial
                // disambiguation slop.
                coordinator.last = x
                handler.moved(0)
            case .changed:
                handler.moved(x - coordinator.last)
                coordinator.last = x
            case .ended: handler.ended(recognizer.velocity(in: recognizer.view).x)
            case .cancelled, .failed: handler.ended(0)
            default: break
            }
        }
    }
#endif
