import SwiftUI

/// How far a sideways swipe has moved a page, and whether that turns it.
nonisolated struct PageSwipe: Equatable, Sendable {
    /// Swiping this far always turns the page, however wide it is.
    private static let farEnough: CGFloat = 200
    /// How long a page keeps the speed of the fingers when they let go, in seconds.
    private static let glide: CGFloat = 0.2

    let width: CGFloat
    /// Points moved toward the next page. Stops at a whole page, so one swipe turns one page.
    private(set) var distance: CGFloat = 0

    init(width: CGFloat) { self.width = max(width, 1) }

    var pages: CGFloat { distance / width }

    mutating func move(by points: CGFloat) {
        distance = min(max(distance + points, -width), width)
    }

    /// The page to turn to when the fingers let go: 1 for the next, -1 for the previous, or 0 to
    /// stay. `speed` is in points per second, toward the next page.
    func turn(at speed: CGFloat) -> Int {
        let end = distance + speed * Self.glide
        // A flick back toward the start never turns to the page on the other side.
        guard abs(end) >= min(width / 2, Self.farEnough), end * distance > 0 else { return 0 }
        return end > 0 ? 1 : -1
    }
}

extension View {
    /// Swiping sideways moves the pages of `travel`: with two fingers on a trackpad, or one on
    /// iPhone.
    ///
    /// - Parameters:
    ///   - margin: Width of this view that isn't part of a page.
    ///   - isEnabled: Checked when a swipe begins.
    ///   - began: Called once the fingers are clearly moving sideways.
    ///   - turn: Turns `travel` to the next page (1) or the previous one (-1).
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

    /// Content that moves left uncovers the next page, or the previous one in a right-to-left
    /// layout.
    private var forward: CGFloat { layoutDirection == .leftToRight ? -1 : 1 }
}

/// Receives a sideways swipe. Distances and speeds are those of the content, which moves right
/// when they are positive.
struct SwipeHandler {
    var isEnabled: () -> Bool
    var moved: (CGFloat) -> Void
    /// Called with the speed the fingers had, in points per second.
    var ended: (CGFloat) -> Void
    /// One step of a mouse wheel: 1 to the right, or -1 to the left.
    var stepped: (Int) -> Void
}

#if os(iOS)
    /// A finger moving sideways, or two fingers on a trackpad. Leaves everything else to the
    /// views below it.
    struct SwipePan: UIGestureRecognizerRepresentable {
        final class Coordinator: NSObject, UIGestureRecognizerDelegate {
            var handler: SwipeHandler?
            var last: CGFloat = 0

            func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
                SidewaysSwipe.isSideways(recognizer) && handler?.isEnabled() == true
            }

            /// A scroll view waits to see whether the movement is sideways, which it is only told
            /// once.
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
                // Starts from here, so the page doesn't jump by the distance it took to tell
                // that the swipe is sideways.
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
