import SwiftUI

/// Pop-up choice menu styled to match Daze controls on macOS and touch-sized on iOS.
/// For full-row pickers, use `EditorChoiceRow` or `FormPicker` instead.
struct ChoiceMenu<Value: Hashable, Choices: View>: View {
    let label: LocalizedStringKey
    @Binding var selection: Value
    /// Text for the currently selected value.
    let current: Text
    /// Optional color swatch for the selected value.
    var swatch: Color?
    @ViewBuilder let choices: Choices

    init(
        _ label: LocalizedStringKey, selection: Binding<Value>, current: Text,
        swatch: Color? = nil, @ViewBuilder choices: () -> Choices
    ) {
        self.label = label
        _selection = selection
        self.current = current
        self.swatch = swatch
        self.choices = choices()
    }

    #if os(macOS)
        var body: some View {
            Menu {
                Picker(label, selection: $selection) { choices }
                    .pickerStyle(.inline)
                    .labelsHidden()
            } label: {
                HStack(alignment: .firstTextBaseline, spacing: Theme.Space.s) {
                    if let swatch { CalendarSwatchMark(color: swatch) }
                    current
                }
            }
            .menuStyle(.button)
            .menuIndicator(.hidden)
            .buttonStyle(.dazeChoice)
            .fixedSize()
            .accessibilityLabel(label)
            .accessibilityValue(current)
        }
    #else
        @Environment(\.dynamicTypeSize) private var typeSize

        var body: some View {
            if typeSize.isAccessibilitySize {
                // System menu pickers truncate labels that need multiple lines.
                Menu {
                    Picker(label, selection: $selection) { choices }
                        .pickerStyle(.inline)
                        .labelsHidden()
                } label: {
                    ChoiceWords(current: current, swatch: swatch)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(.rect)
                }
                .accessibilityLabel(label)
                .accessibilityValue(current)
                // Ensures VoiceOver activates the menu button rather than the merged row midpoint.
                .accessibilityActivationPoint(.center)
            } else {
                Picker(label, selection: $selection) { choices }
                    .pickerStyle(.menu)
                    .labelsHidden()
            }
        }
    #endif
}

#if os(iOS)
    /// Multiline menu choice label used at iOS accessibility text sizes.
    struct ChoiceWords: View {
        let current: Text
        let swatch: Color?

        var body: some View {
            HStack(spacing: Theme.Space.s) {
                if let swatch { CalendarSwatchMark(color: swatch) }
                current.multilineTextAlignment(.leading)
                Image(systemName: "chevron.up.chevron.down")
                    .imageScale(.small)
                    .accessibilityHidden(true)
            }
        }
    }
#endif
