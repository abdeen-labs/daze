import SwiftUI

/// A few choices side by side, with the chosen one in the accent. Arrow keys move between them.
struct SegmentedChoice<Value: Hashable>: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.layoutDirection) private var layoutDirection
    @Environment(\.colorSchemeContrast) private var contrast
    @Namespace private var namespace

    let label: LocalizedStringKey
    @Binding var selection: Value
    let choices: [Value]
    /// Shares the width evenly instead of being as wide as its words.
    var fillsWidth = false
    let name: (Value) -> Text

    var body: some View {
        HStack(spacing: 0) {
            ForEach(choices, id: \.self) { choice in
                segment(choice)
            }
        }
        .padding(3)
        .background { Pill().fill(.dazeLane) }
        .overlay {
            if contrast == .increased { Pill().strokeBorder(.dazeMuted, lineWidth: 1.5) }
        }
        .animation(reduceMotion ? nil : Theme.Motion.slide, value: selection)
        #if os(macOS)
            .focusRing(Pill())
            .focusable(interactions: .activate)
            .onMoveCommand { direction in
                switch direction {
                case .left: step(layoutDirection == .leftToRight ? -1 : 1)
                case .right: step(layoutDirection == .leftToRight ? 1 : -1)
                default: break
                }
            }
        #endif
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
        .accessibilityAddTraits(.isTabBar)
    }

    private func segment(_ choice: Value) -> some View {
        let isSelected = choice == selection
        return Button {
            selection = choice
        } label: {
            name(choice)
                .font(Theme.Typeface.strong)
                .onMacOneLine()
                .foregroundStyle(isSelected ? .dazeOnAccent : .dazeMuted)
                .padding(.horizontal, 15)
                .frame(maxWidth: fillsWidth ? .infinity : nil, minHeight: Theme.Control.height - 4)
                .background {
                    if isSelected {
                        Pill().fill(.dazeAccent)
                            .matchedGeometryEffect(id: "selection", in: namespace)
                    }
                }
                .contentShape(Pill())
        }
        .buttonStyle(.plain)
        .focusable(false)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    private func step(_ offset: Int) {
        guard let index = choices.firstIndex(of: selection), choices.indices.contains(index + offset)
        else { return }
        selection = choices[index + offset]
    }
}
