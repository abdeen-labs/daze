import SwiftUI

/// How a control looks at one moment. The styles fill it in from the pointer and the
/// environment.
nonisolated struct ControlState: Equatable {
    var isHovered = false
    var isPressed = false
    var isSelected = false
}

/// The soft fill behind Daze's controls, stronger under the pointer and when pressed.
nonisolated struct ControlFill: ShapeStyle {
    /// Whether there is something to see before the pointer arrives.
    let isVisibleAtRest: Bool
    let state: ControlState

    func resolve(in environment: EnvironmentValues) -> Color {
        let steps: (rest: Double, hovered: Double, pressed: Double) =
            environment.colorScheme == .dark ? (0.09, 0.14, 0.2) : (0.07, 0.11, 0.16)
        let isRaised = isVisibleAtRest || state.isSelected
        return .primary.opacity(
            state.isPressed ? steps.pressed
                : state.isHovered ? (isRaised ? steps.hovered : steps.rest)
                : isRaised ? steps.rest : 0)
    }
}

nonisolated enum ControlKind {
    /// The one thing a window or sheet is for.
    case primary
    /// Any other button.
    case secondary
    /// Words or a symbol alone, until the pointer is over it.
    case quiet
}

/// The body every button, menu and segment shares: its shape, fill, edge and height.
struct ControlFace<Label: View>: View {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.colorSchemeContrast) private var contrast

    let kind: ControlKind
    let state: ControlState
    var size = ControlExtent.regular
    /// As narrow as its label, for a symbol without words.
    var isIcon = false
    /// Beside the label, if not what the size has.
    var padding: CGFloat?
    var isDestructive = false
    @ViewBuilder let label: Label

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.control)
        label
            .lineLimit(1)
            .fontWeight(kind == .primary ? .semibold : nil)
            .foregroundStyle(ink)
            .padding(.horizontal, padding ?? (isIcon ? 0 : size.padding))
            .frame(minWidth: isIcon ? size.iconWidth : nil, minHeight: size.height)
            .background {
                if kind == .primary {
                    shape.fill(.dazeAccent)
                    shape.fill(.black.opacity(state.isPressed ? 0.18 : state.isHovered ? 0.09 : 0))
                } else {
                    shape.fill(ControlFill(isVisibleAtRest: kind == .secondary, state: state))
                }
                if contrast == .increased, kind != .quiet || state.isSelected {
                    shape.strokeBorder(.primary.opacity(0.55))
                }
            }
            .opacity(isEnabled ? 1 : 0.4)
            // Where the keyboard focus ring goes. Outside the shape's own box, clicks still
            // count as far as `reach`.
            .focusRing(shape)
            .padding(.vertical, size.reach)
            .contentShape(.interaction, .rect)
    }

    private var ink: AnyShapeStyle {
        if kind == .primary { return AnyShapeStyle(.white) }
        if isDestructive { return AnyShapeStyle(.red) }
        // Small symbols stay in the background until they are pointed at.
        let isFaint = isIcon && size == .small && !state.isHovered && !state.isPressed
        return isFaint ? AnyShapeStyle(.secondary) : AnyShapeStyle(.primary)
    }
}

/// How large a control is.
nonisolated enum ControlExtent {
    case small, regular
    /// As drawn in `regular`, with the taller click area a toolbar's own buttons have.
    case toolbar

    var height: CGFloat { self == .small ? 24 : 28 }
    var padding: CGFloat { self == .small ? Theme.Space.m : Theme.Space.l }
    var iconWidth: CGFloat { self == .toolbar ? 32 : height }
    var reach: CGFloat { self == .toolbar ? Theme.Space.xs : 0 }
}

extension View {
    /// Gives the system's keyboard focus ring the control's own shape. Only the Mac has one
    /// that can be shaped.
    func focusRing(_ shape: some Shape) -> some View {
        #if os(macOS)
            contentShape(.focusEffect, shape)
        #else
            self
        #endif
    }
}
