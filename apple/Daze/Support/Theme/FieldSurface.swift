import SwiftUI

/// The box of a text field: a soft fill, with an outline while it is being typed in.
struct FieldSurface: ViewModifier {
    @Environment(\.colorSchemeContrast) private var contrast
    @FocusState private var isFocused: Bool

    let label: LocalizedStringKey

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.control)
        content
            .textFieldStyle(.plain)
            .focused($isFocused)
            // A plain text field has no name of its own, only its placeholder.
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
    /// `label` names the field for VoiceOver. On iPhone the form's row is the field's box.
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
