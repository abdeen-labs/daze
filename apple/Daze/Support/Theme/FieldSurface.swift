import SwiftUI

/// Styled text field container with focus ring and high-contrast border support.
struct FieldSurface: ViewModifier {
    @Environment(\.colorSchemeContrast) private var contrast
    @FocusState private var isFocused: Bool

    let label: LocalizedStringKey

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.control)
        content
            .textFieldStyle(.plain)
            .focused($isFocused)
            // Plain text fields expose only their placeholder unless given an explicit accessibility label.
            .accessibilityLabel(label)
            .padding(.horizontal, Theme.Space.m)
            .padding(.vertical, Theme.Space.s - 1)
            .frame(minHeight: Theme.Editor.rowHeight)
            .background {
                shape.fill(ControlFill(isVisibleAtRest: true, state: ControlState()))
                if isFocused {
                    shape.strokeBorder(.dazeAccentInk, lineWidth: 1.5)
                } else if contrast == .increased {
                    shape.strokeBorder(.primary.opacity(0.55))
                }
            }
    }
}

extension View {
    /// Styles a text field with an explicit VoiceOver label (`label`). On iOS, the form row provides the frame.
    @ViewBuilder func fieldSurface(_ label: LocalizedStringKey) -> some View {
        #if os(macOS)
            modifier(FieldSurface(label: label))
        #else
            textFieldStyle(.plain)
                .multilineTextAlignment(.trailing)
                .accessibilityLabel(label)
        #endif
    }
}
