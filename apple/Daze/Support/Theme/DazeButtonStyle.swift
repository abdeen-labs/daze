import SwiftUI

/// Custom macOS button style preserving system focus rings, keyboard activation, and VoiceOver.
struct DazeButtonStyle: ButtonStyle {
    let kind: ControlKind
    var size = ControlExtent.regular
    /// Renders only the label's icon.
    var isIcon = false
    /// Appends a downward chevron for buttons that open a menu or picker.
    var opensChoices = false

    func makeBody(configuration: Configuration) -> some View {
        Face(configuration: configuration, style: self)
    }

    private struct Face: View {
        @Environment(\.accessibilityReduceMotion) private var reduceMotion
        @Environment(\.isEnabled) private var isEnabled
        @State private var isHovered = false

        let configuration: Configuration
        let style: DazeButtonStyle

        var body: some View {
            let state = ControlState(
                isHovered: isHovered && isEnabled, isPressed: configuration.isPressed)
            ControlFace(
                kind: style.kind, state: state, size: style.size, isIcon: style.isIcon,
                // Align horizontally with surrounding field text.
                padding: style.opensChoices ? Theme.Space.m : nil,
                isDestructive: configuration.role == .destructive
            ) {
                if style.isIcon {
                    configuration.label.labelStyle(.iconOnly)
                } else if style.opensChoices {
                    ChoiceLabel { configuration.label }
                } else {
                    configuration.label
                }
            }
            .onHover { isHovered = $0 }
            .animation(reduceMotion ? nil : Theme.Motion.hover, value: state)
        }
    }
}

extension ButtonStyle where Self == DazeButtonStyle {
    static var dazePrimary: DazeButtonStyle { .init(kind: .primary) }
    static var dazeSecondary: DazeButtonStyle { .init(kind: .secondary) }
    static var dazeQuiet: DazeButtonStyle { .init(kind: .quiet) }
    static var dazeIcon: DazeButtonStyle { .init(kind: .quiet, isIcon: true) }
    /// Quiet choice button with a trailing chevron.
    static var dazeChoice: DazeButtonStyle { .init(kind: .quiet, opensChoices: true) }
}

/// Selected value paired with a trailing dropdown chevron.
struct ChoiceLabel<Value: View>: View {
    @ViewBuilder let value: Value

    var body: some View {
        HStack(spacing: Theme.Space.s) {
            value
            Image(systemName: "chevron.down")
                .font(.system(size: 9, weight: .semibold))
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
        }
    }
}
