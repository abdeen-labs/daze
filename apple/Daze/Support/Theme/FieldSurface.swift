import SwiftUI

/// Rounded surface modifier for text fields with accent focus and danger validation rings.
struct FieldSurface: ViewModifier {
    @Environment(\.colorSchemeContrast) private var contrast
    @FocusState private var isFocused: Bool

    let label: LocalizedStringKey
    var isInvalid = false

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.field)
        content
            .textFieldStyle(.plain)
            .focused($isFocused)
            // Plain text fields expose only their prompt to VoiceOver without an explicit label.
            .accessibilityLabel(label)
            .padding(.horizontal, 13)
            .padding(.vertical, 8)
            .frame(minHeight: Theme.Control.fieldHeight)
            .background {
                shape.fill(.dazeLane)
                if isInvalid {
                    shape.strokeBorder(.dazeDanger, lineWidth: 2)
                } else if isFocused {
                    shape.strokeBorder(.dazeAccent, lineWidth: 2)
                } else if contrast == .increased {
                    shape.strokeBorder(.dazeMuted, lineWidth: 1.5)
                }
            }
            // Make the entire padded surface focus the field on tap.
            .contentShape(.rect)
            .onTapGesture { isFocused = true }
            .typingArea()
    }
}

extension View {
    /// Applies standard Daze field styling and sets `label` for VoiceOver.
    func fieldSurface(_ label: LocalizedStringKey, isInvalid: Bool = false) -> some View {
        modifier(FieldSurface(label: label, isInvalid: isInvalid))
    }
}
