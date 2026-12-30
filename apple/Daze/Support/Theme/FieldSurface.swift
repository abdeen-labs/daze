import SwiftUI

/// The rounded gray box around a text field, with an outline in the accent while typing.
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
            // A plain field has only its placeholder otherwise.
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
            // The padding around the words is part of the field.
            .contentShape(.rect)
            .onTapGesture { isFocused = true }
    }
}

extension View {
    /// Styles a text field. `label` is for VoiceOver.
    func fieldSurface(_ label: LocalizedStringKey, isInvalid: Bool = false) -> some View {
        modifier(FieldSurface(label: label, isInvalid: isInvalid))
    }
}
