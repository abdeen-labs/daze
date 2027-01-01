import SwiftUI

/// Pill button showing the current selection and opening a floating menu. `choices` uses standard
/// `Picker`-style `.tag(_:)`, `Section`, and divider content.
struct ChoiceMenu<Value: Hashable, Choices: View>: View {
    @State private var isOpen = false

    let label: LocalizedStringKey
    @Binding var selection: Value
    /// Display text for the currently selected value.
    let current: Text
    /// Optional calendar color hex shown as a leading dot.
    var hex: String?
    /// Renders as a full-width row button with the label leading and current value trailing.
    var isRow = false
    @ViewBuilder let choices: Choices

    init(
        _ label: LocalizedStringKey, selection: Binding<Value>, current: Text, hex: String? = nil,
        isRow: Bool = false, @ViewBuilder choices: () -> Choices
    ) {
        self.label = label
        _selection = selection
        self.current = current
        self.hex = hex
        self.isRow = isRow
        self.choices = choices()
    }

    var body: some View {
        Button {
            isOpen = true
        } label: {
            HStack(spacing: Theme.Space.m) {
                if let hex { CalendarDot(hex: hex) }
                current
            }
        }
        .buttonStyle(ChoiceButtonStyle(label: isRow ? label : nil))
        .accessibilityLabel(label)
        .accessibilityValue(current)
        .floating(isPresented: $isOpen, edge: isRow ? .trailing : .leading) {
            ChoiceList(selection: $selection, close: { isOpen = false }) { choices }
        }
    }
}

/// Floating option list supporting pointer hover, Up/Down arrow navigation, and Return/Space
/// selection.
private struct ChoiceList<Value: Hashable, Choices: View>: View {
    @Binding var selection: Value
    let close: () -> Void
    @ViewBuilder let choices: Choices

    var body: some View {
        Group(sections: choices) { sections in
            ChoiceRows(selection: $selection, sections: sections, close: close)
        }
    }
}

private struct ChoiceRows<Value: Hashable>: View {
    @FocusState private var isFocused: Bool
    @State private var pointed: Value?

    @Binding var selection: Value
    let sections: SectionCollection
    let close: () -> Void

    var body: some View {
        MenuScroll {
            ForEach(sections) { section in
                if !section.header.isEmpty {
                    section.header
                        .font(Theme.Typeface.note)
                        .foregroundStyle(.dazeMuted)
                        .padding(.horizontal, 10)
                        .padding(.top, Theme.Space.m)
                        .padding(.bottom, Theme.Space.xs)
                        .accessibilityAddTraits(.isHeader)
                }
                ForEach(section.content) { choice in
                    if let value = choice.containerValues.tag(for: Value.self) {
                        row(choice, value)
                    } else {
                        MenuLine()
                    }
                }
            }
        }
        .focusable()
        .focusEffectDisabled()
        .focused($isFocused)
        .onAppear {
            isFocused = true
            pointed = selection
        }
        .onKeyPress(keys: [.upArrow, .downArrow]) { press in
            step(press.key == .upArrow ? -1 : 1)
            return .handled
        }
        .onKeyPress(keys: [.return, .space]) { _ in
            if let pointed { choose(pointed) }
            return .handled
        }
        .onKeyPress(.escape) {
            close()
            return .handled
        }
    }

    private func row(_ choice: Subview, _ value: Value) -> some View {
        let isSelected = value == selection
        return Button {
            choose(value)
        } label: {
            HStack(spacing: 10) {
                choice.fontWeight(isSelected ? .bold : .semibold)
                Spacer(minLength: Theme.Space.l)
                Icon(.check, size: 14).opacity(isSelected ? 1 : 0)
            }
            .menuRow(isPointed: pointed == value)
        }
        .buttonStyle(.plain)
        .focusable(false)
        .onHover { if $0 { pointed = value } }
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    private var values: [Value] {
        sections.flatMap { $0.content.compactMap { $0.containerValues.tag(for: Value.self) } }
    }

    private func step(_ offset: Int) {
        let values = values
        let index = pointed.flatMap(values.firstIndex) ?? (offset > 0 ? -1 : values.count)
        if values.indices.contains(index + offset) { pointed = values[index + offset] }
    }

    private func choose(_ value: Value) {
        Theme.Motion.run { selection = value }
        close()
    }
}

/// Button that presents a floating menu of `CommandButton` actions.
struct ActionMenu<Label: View, Style: ButtonStyle, Rows: View>: View {
    @State private var isOpen = false

    let style: Style
    var edge = HorizontalEdge.trailing
    @ViewBuilder let label: Label
    @ViewBuilder let rows: Rows

    var body: some View {
        Button {
            isOpen = true
        } label: {
            label
        }
        .buttonStyle(style)
        .floating(isPresented: $isOpen, edge: edge) {
            CommandRows(close: { isOpen = false }) { rows }
        }
    }
}

private struct CommandRows<Rows: View>: View {
    @FocusState private var isFocused: Bool

    let close: () -> Void
    @ViewBuilder let rows: Rows

    var body: some View {
        MenuScroll { rows }
            .buttonStyle(CommandRowStyle())
            .environment(\.closeFloating, close)
            .focusable()
            .focusEffectDisabled()
            .focused($isFocused)
            .onAppear { isFocused = true }
            .onKeyPress(.escape) {
                close()
                return .handled
            }
    }
}

private struct CommandRowStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View { Row(configuration: configuration) }

    private struct Row: View {
        @State private var isPointed = false

        let configuration: Configuration

        var body: some View {
            configuration.label
                .labelStyle(PillLabelStyle())
                .fontWeight(.semibold)
                .foregroundStyle(configuration.role == .destructive ? .dazeDanger : .dazeInk)
                .frame(maxWidth: .infinity, alignment: .leading)
                .menuRow(isPointed: isPointed || configuration.isPressed)
                .onHover { isPointed = $0 }
        }
    }
}

/// Horizontal 1pt separator between menu groups.
struct MenuLine: View {
    var body: some View {
        Rectangle()
            .fill(.dazeLine)
            .frame(height: 1)
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .accessibilityHidden(true)
    }
}

/// Scroll container that sizes horizontally to its widest row and scrolls vertically when
/// constrained.
private struct MenuScroll<Rows: View>: View {
    @ViewBuilder let rows: Rows

    var body: some View {
        FittingScroll {
            VStack(alignment: .leading, spacing: 0) { rows }
                .frame(minWidth: 158)
                .padding(6)
        }
        .fixedSize(horizontal: true, vertical: false)
        .background(.dazeCard)
    }
}

extension View {
    fileprivate func menuRow(isPointed: Bool) -> some View {
        font(Theme.Typeface.body)
            .padding(.horizontal, 10)
            .frame(minHeight: Theme.Control.menuRow)
            .background {
                if isPointed {
                    RoundedRectangle(cornerRadius: Theme.Radius.menuRow).fill(.dazeHighlight)
                }
            }
            .contentShape(.rect)
    }
}
