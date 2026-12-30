#if os(macOS)
    import SwiftUI

    /// A row of choices in words, with a soft fill behind the chosen one that slides to the
    /// next. The keyboard treats it as one control, as it does the system's: Tab reaches it
    /// and the arrow keys choose.
    struct SegmentedChoice<Value: Hashable>: View {
        @Environment(\.accessibilityReduceMotion) private var reduceMotion
        @Environment(\.layoutDirection) private var layoutDirection
        @Namespace private var namespace

        let label: LocalizedStringKey
        @Binding var selection: Value
        let choices: [Value]
        var size = ControlExtent.regular
        let name: (Value) -> Text

        var body: some View {
            HStack(spacing: Theme.Space.xxs) {
                ForEach(choices, id: \.self) { choice in
                    Button {
                        selection = choice
                    } label: {
                        name(choice)
                    }
                    .buttonStyle(
                        SegmentStyle(
                            isSelected: choice == selection, size: size, namespace: namespace))
                    .focusable(false)
                    .accessibilityAddTraits(choice == selection ? .isSelected : [])
                }
            }
            .animation(reduceMotion ? nil : Theme.Motion.slide, value: selection)
            .focusRing(.rect(cornerRadius: Theme.Radius.control))
            .focusable(interactions: .activate)
            .onMoveCommand { direction in
                switch direction {
                case .left: step(layoutDirection == .leftToRight ? -1 : 1)
                case .right: step(layoutDirection == .leftToRight ? 1 : -1)
                default: break
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(label)
            .accessibilityAddTraits(.isTabBar)
        }

        private func step(_ offset: Int) {
            guard let index = choices.firstIndex(of: selection),
                choices.indices.contains(index + offset)
            else { return }
            selection = choices[index + offset]
        }
    }

    private struct SegmentStyle: ButtonStyle {
        let isSelected: Bool
        let size: ControlExtent
        let namespace: Namespace.ID

        func makeBody(configuration: Configuration) -> some View {
            Segment(configuration: configuration, style: self)
        }

        private struct Segment: View {
            @State private var isHovered = false

            let configuration: Configuration
            let style: SegmentStyle

            var body: some View {
                SegmentFace(
                    state: ControlState(
                        isHovered: isHovered, isPressed: configuration.isPressed,
                        isSelected: style.isSelected),
                    size: style.size, namespace: style.namespace
                ) {
                    configuration.label
                }
                .onHover { isHovered = $0 }
            }
        }
    }

    struct SegmentFace<Label: View>: View {
        @Environment(\.colorSchemeContrast) private var contrast

        let state: ControlState
        var size = ControlExtent.regular
        let namespace: Namespace.ID
        @ViewBuilder let label: Label

        var body: some View {
            let shape = RoundedRectangle(cornerRadius: Theme.Radius.control)
            label
                .fontWeight(.medium)
                .foregroundStyle(
                    state.isSelected || state.isHovered
                        ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary))
                .padding(.horizontal, Theme.Space.l)
                .frame(minHeight: size.height)
                .background {
                    if state.isSelected {
                        shape
                            .fill(ControlFill(isVisibleAtRest: true, state: state))
                            .strokeBorder(.primary.opacity(contrast == .increased ? 0.55 : 0))
                            .matchedGeometryEffect(id: "selection", in: namespace)
                    } else if state.isPressed {
                        shape.fill(ControlFill(isVisibleAtRest: false, state: state))
                    }
                }
                .padding(.vertical, size.reach)
                .contentShape(.interaction, .rect)
        }
    }
#endif
