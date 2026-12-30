import SwiftUI

/// A pop-up menu that looks like Daze's other controls. The menu it opens is the
/// system's, with a checkmark at the current choice. On iPhone it is the
/// system's, or looks like it, so that it is large enough to touch. Only the menu itself opens
/// it, so where it is all a row holds, use `EditorChoiceRow` or `FormPicker` instead.
struct ChoiceMenu<Value: Hashable, Choices: View>: View {
    let label: LocalizedStringKey
    @Binding var selection: Value
    /// The current choice in words.
    let current: Text
    /// The color of the current choice, where it has one.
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
                // The system cuts off its own label where the words need a second line.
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
                // The form joins this to its label, and the middle of both opens nothing.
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
    /// The current choice as the system shows it in a menu's row, but on as many lines as it needs.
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
