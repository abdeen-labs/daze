import SwiftUI

/// Wrapping group of single-select pill buttons.
struct ChoicePills<Value: Hashable>: View {
    struct Choice {
        let value: Value
        let title: String
        /// Optional calendar color hex used for the indicator dot and selected fill.
        var hex: String?
    }

    let label: LocalizedStringKey
    @Binding var selection: Value
    let choices: [Choice]

    var body: some View {
        WrappingLine(spacing: Theme.Control.pillSpacing) {
            ForEach(choices, id: \.value) { choice in
                let isSelected = choice.value == selection
                Button {
                    // Animated because other rows often depend on the choice.
                    Theme.Motion.run { selection = choice.value }
                } label: {
                    HStack(spacing: 7) {
                        if let hex = choice.hex {
                            if isSelected {
                                Icon(.check, size: 14).transition(.grow)
                            } else {
                                CalendarDot(hex: hex).transition(.grow)
                            }
                        }
                        Text(choice.title)
                    }
                }
                .buttonStyle(PillStyle(isSelected: isSelected, hex: choice.hex))
                .accessibilityAddTraits(isSelected ? .isSelected : [])
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
    }
}

/// Compact pill button style using neutral fill at rest and the accent or calendar color when
/// selected.
struct PillStyle: ButtonStyle {
    var isSelected = false
    var hex: String?
    var height = Theme.Control.pill

    func makeBody(configuration: Configuration) -> some View {
        Face(configuration: configuration, style: self)
    }

    private struct Face: View {
        @Environment(\.colorScheme) private var colorScheme
        @Environment(\.colorSchemeContrast) private var contrast
        @Environment(\.isEnabled) private var isEnabled
        @State private var isHovered = false

        let configuration: Configuration
        let style: PillStyle

        var body: some View {
            let palette = style.hex.map { EventPalette(hex: $0, colorScheme, contrast) }
            let shade = configuration.isPressed ? 0.12 : isHovered && isEnabled ? 0.06 : 0
            configuration.label
                .font(Theme.Typeface.strong)
                .labelStyle(PillLabelStyle())
                .foregroundStyle(ink(palette))
                .lineLimit(1)
                .padding(.horizontal, 12)
                .padding(.vertical, 4)
                .frame(minHeight: style.height)
                .background {
                    if style.isSelected {
                        Pill().fill(
                            palette.map { AnyShapeStyle($0.fill.color) } ?? AnyShapeStyle(.dazeAccent))
                    } else {
                        Pill().fill(.dazeLane)
                        if contrast == .increased { Pill().strokeBorder(.dazeMuted, lineWidth: 1.5) }
                    }
                    Pill().fill(.dazeInk.opacity(shade))
                }
                .opacity(isEnabled ? 1 : 0.42)
                .focusRing(Pill())
                .contentShape(Pill())
                .onHover { isHovered = $0 }
                .animation(Theme.Motion.hover, value: shade)
                .animation(Theme.Motion.hover, value: style.isSelected)
                .pressEffect(configuration.isPressed)
        }

        private func ink(_ palette: EventPalette?) -> AnyShapeStyle {
            guard style.isSelected else { return AnyShapeStyle(.dazeInk) }
            return palette.map { AnyShapeStyle($0.text.color) } ?? AnyShapeStyle(.dazeOnAccent)
        }
    }
}
