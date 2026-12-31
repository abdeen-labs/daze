import SwiftUI

/// Segmented pill control with an accent selection indicator and arrow-key navigation on macOS.
struct SegmentedChoice<Value: Hashable>: View {
    @Environment(\.layoutDirection) private var layoutDirection
    @Environment(\.colorSchemeContrast) private var contrast
    @Namespace private var namespace
    /// The segment under the pointer.
    @State private var pointed: Value?

    let label: LocalizedStringKey
    @Binding var selection: Value
    let choices: [Value]
    /// Distributes width evenly across segments instead of sizing each to its label.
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
        .motion(Theme.Motion.slide, value: selection)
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
        let isPointed = choice == pointed
        return Button {
            selection = choice
        } label: {
            name(choice)
                .font(Theme.Typeface.strong)
                .onMacOneLine()
                .foregroundStyle(isSelected ? .dazeOnAccent : isPointed ? .dazeInk : .dazeMuted)
                .animation(Theme.Motion.hover, value: isPointed)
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
        .onHover { isOver in
            if isOver { pointed = choice } else if pointed == choice { pointed = nil }
        }
        .focusable(false)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    private func step(_ offset: Int) {
        guard let index = choices.firstIndex(of: selection), choices.indices.contains(index + offset)
        else { return }
        selection = choices[index + offset]
    }
}
