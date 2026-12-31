import SwiftUI

nonisolated extension Theme {
    /// Animation curves, from the quickest to the longest.
    enum Motion {
        /// Color changes under the pointer, presses, and selection.
        static let hover = Animation.easeOut(duration: 0.12)
        /// A dragged item moving from one step to the next.
        static let snap = Animation.snappy(duration: 0.13)
        /// A menu, card, or dialog closing.
        static let leave = Animation.easeOut(duration: 0.13)
        /// A menu, card, or dialog opening.
        static let appear = Animation.snappy(duration: 0.24, extraBounce: 0.08)
        /// Content moving or changing size within a view.
        static let slide = Animation.snappy(duration: 0.24)
        /// A whole page of the calendar moving.
        static let page = Animation.smooth(duration: 0.32)

        /// Whether the system asks for reduced motion. Views read
        /// `\.accessibilityReduceMotion` instead.
        @MainActor static var isReduced: Bool {
            #if os(macOS)
                NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
            #else
                UIAccessibility.isReduceMotionEnabled
            #endif
        }

        /// Animates the changes `body` makes, or makes them at once under Reduce Motion.
        @MainActor static func run<Result>(
            _ animation: Animation = slide, _ body: () throws -> Result
        ) rethrows -> Result {
            try withAnimation(isReduced ? nil : animation, body)
        }
    }
}

extension View {
    /// Animates movement when `value` changes. Under Reduce Motion, changes apply at once.
    /// A nil `animation` also applies them at once.
    func motion(_ animation: Animation?, value: some Equatable) -> some View {
        modifier(Motion(animation: animation, value: value))
    }

    /// Shrinks a pressed control slightly.
    func pressEffect(_ isPressed: Bool) -> some View {
        modifier(PressEffect(isPressed: isPressed))
    }
}

private struct Motion<Value: Equatable>: ViewModifier {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    let animation: Animation?
    let value: Value

    func body(content: Content) -> some View {
        content.animation(reduceMotion ? nil : animation, value: value)
    }
}

private struct PressEffect: ViewModifier {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    let isPressed: Bool

    func body(content: Content) -> some View {
        content
            .scaleEffect(isPressed && !reduceMotion ? 0.96 : 1)
            .animation(Theme.Motion.hover, value: isPressed)
    }
}

extension View {
    /// Shades a calendar item while the pointer is over it. Does nothing on iPhone.
    func hoverShade(_ shape: some Shape) -> some View {
        #if os(macOS)
            modifier(HoverShade(shape: shape))
        #else
            self
        #endif
    }
}

#if os(macOS)
    private struct HoverShade<S: Shape>: ViewModifier {
        @State private var isHovered = false

        let shape: S

        func body(content: Content) -> some View {
            content
                .overlay {
                    shape.fill(.dazeInk.opacity(isHovered ? 0.07 : 0)).allowsHitTesting(false)
                }
                .onHover { isHovered = $0 }
                .animation(Theme.Motion.hover, value: isHovered)
        }
    }

    extension View {
        /// Shades a pill behind a clickable label while the pointer is over it.
        func hoverPill() -> some View { modifier(HoverPill()) }
    }

    private struct HoverPill: ViewModifier {
        @State private var isHovered = false

        func body(content: Content) -> some View {
            content
                .background(.dazeInk.opacity(isHovered ? 0.08 : 0), in: Pill())
                .contentShape(Pill())
                .onHover { isHovered = $0 }
                .animation(Theme.Motion.hover, value: isHovered)
        }
    }
#endif

// MARK: - Growing

/// Fades while growing out of `anchor`. Only fades under Reduce Motion.
struct GrowTransition: Transition {
    var scale: CGFloat = 0.9
    var anchor = UnitPoint.center

    func body(content: Content, phase: TransitionPhase) -> some View {
        content.modifier(Zoomed(scale: phase.isIdentity ? 1 : scale, anchor: anchor))
            .opacity(phase.isIdentity ? 1 : 0)
    }
}

struct Zoomed: ViewModifier {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    let scale: CGFloat
    let anchor: UnitPoint

    func body(content: Content) -> some View {
        content.scaleEffect(reduceMotion ? 1 : scale, anchor: anchor)
    }
}

extension AnyTransition {
    /// For calendar items that are added or removed.
    static var grow: AnyTransition { AnyTransition(GrowTransition()) }

    /// For a floating card that opens from `point`: quicker to close than to open.
    static func card(from point: UnitPoint) -> AnyTransition {
        let grow = AnyTransition(GrowTransition(scale: 0.92, anchor: point))
        return .asymmetric(
            insertion: grow.animation(Theme.Motion.appear),
            removal: grow.animation(Theme.Motion.leave))
    }
}

// MARK: - Fitting height

/// Vertical scroll view as tall as its content, up to `maxHeight`. Once it is on screen,
/// changes in height animate.
struct FittingScroll<Content: View>: View {
    var maxHeight: CGFloat = .infinity
    @ViewBuilder let content: Content

    @State private var height: CGFloat?
    @State private var shownAt = ContinuousClock.now

    var body: some View {
        ScrollView {
            content.onGeometryChange(for: CGFloat.self, of: \.size.height) { new in
                // Content that loads while the view is still opening sets its first height.
                let isSettled = ContinuousClock.now - shownAt > .milliseconds(120)
                if height != nil, isSettled {
                    Theme.Motion.run { height = new }
                } else {
                    height = new
                }
            }
        }
        .scrollBounceBehavior(.basedOnSize)
        .frame(maxHeight: min(height ?? maxHeight, maxHeight))
    }
}
