import SwiftUI

nonisolated extension Theme {
    /// Standard animation curves ordered from shortest to longest duration.
    enum Motion {
        /// Hover highlights, press states, and selection changes.
        static let hover = Animation.easeOut(duration: 0.12)
        /// Drag preview snapping between discrete time or day increments.
        static let snap = Animation.snappy(duration: 0.13)
        /// Dismissal transition for menus, cards, and dialogs.
        static let leave = Animation.easeOut(duration: 0.13)
        /// Presentation transition for menus, cards, and dialogs.
        static let appear = Animation.snappy(duration: 0.24, extraBounce: 0.08)
        /// In-place layout and content size changes.
        static let slide = Animation.snappy(duration: 0.24)
        /// Full-page calendar navigation transitions.
        static let page = Animation.smooth(duration: 0.32)

        /// System Reduce Motion preference for imperative animations. SwiftUI views should read
        /// `\.accessibilityReduceMotion` from the environment instead.
        @MainActor static var isReduced: Bool {
            #if os(macOS)
                NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
            #else
                UIAccessibility.isReduceMotionEnabled
            #endif
        }

        /// Runs `body` with `animation`, or applies changes immediately when Reduce Motion is
        /// enabled.
        @MainActor static func run<Result>(
            _ animation: Animation = slide, _ body: () throws -> Result
        ) rethrows -> Result {
            try withAnimation(isReduced ? nil : animation, body)
        }
    }
}

extension View {
    /// Animates changes to `value` using `animation`, applying changes immediately when Reduce
    /// Motion is enabled or `animation` is nil.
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
    /// Applies a subtle hover tint on macOS; no-op on iOS.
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
        /// Draws a pill-shaped hover background behind a clickable label on macOS.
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

/// Fades while scaling from `anchor`; degrades to a pure opacity fade under Reduce Motion.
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
    /// Insertion and removal transition for calendar items.
    static var grow: AnyTransition { AnyTransition(GrowTransition()) }

    /// Asymmetric scale-and-fade transition for floating cards anchored at `point` (faster
    /// dismissal than presentation).
    static func card(from point: UnitPoint) -> AnyTransition {
        let grow = AnyTransition(GrowTransition(scale: 0.92, anchor: point))
        return .asymmetric(
            insertion: grow.animation(Theme.Motion.appear),
            removal: grow.animation(Theme.Motion.leave))
    }
}

// MARK: - Fitting height

/// Vertical scroll view that sizes to its content up to `maxHeight`, animating subsequent
/// height changes after initial presentation.
struct FittingScroll<Content: View>: View {
    var maxHeight: CGFloat = .infinity
    @ViewBuilder let content: Content

    @State private var height: CGFloat?
    @State private var shownAt = ContinuousClock.now

    var body: some View {
        ScrollView {
            content.onGeometryChange(for: CGFloat.self, of: \.size.height) { new in
                // Apply initial height immediately while the view is settling to avoid an opening
                // jump.
                let isSettled = ContinuousClock.now - shownAt > .milliseconds(120)
                if height != nil, isSettled {
                    Theme.Motion.run { height = new }
                } else {
                    height = new
                }
            }
        }
        .scrollBounceBehavior(.basedOnSize)
        .fadesScrollEdges()
        .frame(maxHeight: min(height ?? maxHeight, maxHeight))
    }
}
