import SwiftUI

/// Interaction state for a styled control.
nonisolated struct ControlState: Equatable {
    var isHovered = false
    var isPressed = false
    var isSelected = false
}

/// Subtle fill for Daze controls that intensifies on hover and press.
nonisolated struct ControlFill: ShapeStyle {
    /// Whether the fill is visible in the default resting state.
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
    /// Primary action for a window or sheet.
    case primary
    /// Standard button.
    case secondary
    /// Borderless until hovered or selected.
    case quiet
}

/// Shared visual chrome for buttons, menus, and segments: shape, fill, border, and height.
struct ControlFace<Label: View>: View {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.colorSchemeContrast) private var contrast

    let kind: ControlKind
    let state: ControlState
    var size = ControlExtent.regular
    /// Uses compact square width for icon-only controls.
    var isIcon = false
    /// Horizontal padding override.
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
            // Shape the keyboard focus ring to the control face while extending hit testing via `reach`.
            .focusRing(shape)
            .padding(.vertical, size.reach)
            .contentShape(.interaction, .rect)
    }

    private var ink: AnyShapeStyle {
        if kind == .primary { return AnyShapeStyle(.white) }
        if isDestructive { return AnyShapeStyle(.red) }
        // Keep small icon buttons subdued until hovered or pressed.
        let isFaint = isIcon && size == .small && !state.isHovered && !state.isPressed
        return isFaint ? AnyShapeStyle(.secondary) : AnyShapeStyle(.primary)
    }
}

/// Control size preset.
nonisolated enum ControlExtent {
    case small, regular
    /// Regular visual height with expanded vertical hit area matching toolbar buttons.
    case toolbar

    var height: CGFloat { self == .small ? 24 : 28 }
    var padding: CGFloat { self == .small ? Theme.Space.m : Theme.Space.l }
    var iconWidth: CGFloat { self == .toolbar ? 32 : height }
    var reach: CGFloat { self == .toolbar ? Theme.Space.xs : 0 }
}

extension View {
    /// Matches the macOS keyboard focus ring to the control's shape.
    func focusRing(_ shape: some Shape) -> some View {
        #if os(macOS)
            contentShape(.focusEffect, shape)
        #else
            self
        #endif
    }
}
