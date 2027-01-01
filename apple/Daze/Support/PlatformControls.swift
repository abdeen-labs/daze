import SwiftUI

/// Form row pairing a label with a `ChoiceMenu`.
struct FormPicker<Value: Hashable, Choices: View>: View {
    @Environment(\.isEnabled) private var isEnabled

    let label: LocalizedStringKey
    /// Optional secondary note shown below the label.
    let note: Text?
    @Binding var selection: Value
    /// Text label for the currently selected value.
    let current: Text
    /// Optional calendar color hex for the selected value.
    let hex: String?
    @ViewBuilder let choices: Choices

    init(
        _ label: LocalizedStringKey, note: Text? = nil, selection: Binding<Value>, current: Text,
        hex: String? = nil, @ViewBuilder choices: () -> Choices
    ) {
        self.label = label
        self.note = note
        _selection = selection
        self.current = current
        self.hex = hex
        self.choices = choices()
    }

    var body: some View {
        LabeledContent {
            ChoiceMenu(label, selection: $selection, current: current, hex: hex) { choices }
        } label: {
            // ChoiceMenu exposes the label to VoiceOver directly.
            Text(label)
                .opacity(isEnabled ? 1 : 0.5)
                .accessibilityHidden(true)
            if let note { FormNote(note) }
        }
    }
}

/// Muted secondary explanatory text for form rows.
struct FormNote: View {
    let text: Text

    init(_ text: Text) { self.text = text }

    init(_ key: LocalizedStringKey) { text = Text(key) }

    var body: some View {
        text
            .font(Theme.Typeface.note)
            .foregroundStyle(.dazeMuted)
            .fixedSize(horizontal: false, vertical: true)
    }
}

/// Control label stacked above a `FormNote`.
struct LabelWithNote: View {
    let title: LocalizedStringKey
    let note: LocalizedStringKey

    init(_ title: LocalizedStringKey, note: LocalizedStringKey) {
        self.title = title
        self.note = note
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
            FormNote(note)
        }
    }
}

/// Flow layout that arranges subviews horizontally and wraps onto new lines when needed.
nonisolated struct WrappingLine: Layout {
    /// Expands a subview (such as a text field) to fill remaining width on its line.
    fileprivate struct FillsLine: LayoutValueKey {
        static let defaultValue = false
    }

    var spacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? .infinity
        let lines = lines(of: subviews, width: width)
        let height =
            lines.reduce(0) { $0 + $1.height } + spacing * CGFloat(max(0, lines.count - 1))
        return CGSize(width: lines.map(\.width).max() ?? 0, height: height)
    }

    func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) {
        var y = bounds.minY
        for line in lines(of: subviews, width: bounds.width) {
            var x = bounds.minX
            for item in line.items {
                subviews[item.index].place(
                    at: CGPoint(x: x, y: y + line.height / 2), anchor: .leading,
                    proposal: ProposedViewSize(item.size))
                x += item.size.width + spacing
            }
            y += line.height + spacing
        }
    }

    private struct Line {
        var items: [(index: Int, size: CGSize)] = []
        var width: CGFloat = 0
        var height: CGFloat = 0
    }

    private func lines(of subviews: Subviews, width: CGFloat) -> [Line] {
        var lines = [Line()]
        for index in subviews.indices {
            var size = subviews[index].sizeThatFits(.unspecified)
            if size.width > width {
                size = subviews[index].sizeThatFits(ProposedViewSize(width: width, height: nil))
            }
            let isFirst = lines[lines.count - 1].items.isEmpty
            if !isFirst, lines[lines.count - 1].width + spacing + size.width > width {
                lines.append(Line())
            }
            var line = lines[lines.count - 1]
            let start = line.items.isEmpty ? 0 : line.width + spacing
            if subviews[index][FillsLine.self], width.isFinite {
                size.width = max(size.width, width - start)
            }
            line.items.append((index, size))
            line.width = start + size.width
            line.height = max(line.height, size.height)
            lines[lines.count - 1] = line
        }
        return lines
    }
}

/// Row with leading and trailing controls around text; stacks controls below text at iOS accessibility sizes.
struct WordsBetweenControls<Leading: View, Words: View, Trailing: View>: View {
    #if os(iOS)
        @Environment(\.dynamicTypeSize) private var typeSize
    #endif

    @ViewBuilder let words: Words
    @ViewBuilder let leading: Leading
    @ViewBuilder let trailing: Trailing

    var body: some View {
        #if os(iOS)
            if typeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: Theme.Space.m) {
                    words.frame(maxWidth: .infinity, alignment: .leading)
                    HStack(spacing: Theme.Space.l) {
                        leading
                        Spacer(minLength: 0)
                        trailing
                    }
                }
            } else {
                line
            }
        #else
            line
        #endif
    }

    private var line: some View {
        HStack(spacing: 10) {
            leading
            words
            Spacer(minLength: 0)
            trailing
        }
    }
}

/// Vertically centers a control against the first line of an adjacent title without expanding
/// the line's layout height.
struct BesideTitle<Control: View>: View {
    @ScaledMetric(relativeTo: .body) private var icon: CGFloat = 18

    let font: Font
    /// Explicit width override; defaults to standard icon width so icon buttons align with content edges.
    var width: CGFloat?
    @ViewBuilder let control: Control

    var body: some View {
        Text(verbatim: " ")
            .font(font)
            .hidden()
            .frame(width: width ?? icon)
            .overlay { control.fixedSize() }
    }
}

/// Content paired with action buttons: horizontal on macOS, stacked vertically on iOS.
struct TextWithActions<Content: View, Actions: View>: View {
    @ViewBuilder let content: Content
    @ViewBuilder let actions: Actions

    var body: some View {
        #if os(macOS)
            HStack(spacing: Theme.Space.m) {
                content
                Spacer(minLength: 0)
                actions
            }
        #else
            VStack(alignment: .leading, spacing: Theme.Space.l) {
                content.frame(maxWidth: .infinity, alignment: .leading)
                WrappingLine(spacing: Theme.Space.m) { actions }
            }
        #endif
    }
}

extension View {
    /// Expands to fill remaining width on its line in a `WrappingLine`.
    func fillsLine() -> some View {
        layoutValue(key: WrappingLine.FillsLine.self, value: true)
    }

    /// Disables autocorrection and uses uppercase ASCII input on iOS for pairing/recovery codes.
    @ViewBuilder func codeEntry() -> some View {
        #if os(macOS)
            autocorrectionDisabled()
        #else
            keyboardType(.asciiCapable)
                .textInputAutocapitalization(.characters)
                .autocorrectionDisabled()
        #endif
    }

    /// Truncates to one line on macOS (where tooltips show full text) and wraps on iOS.
    @ViewBuilder func shortenedOnMac(_ mode: Text.TruncationMode = .tail) -> some View {
        #if os(macOS)
            lineLimit(1).truncationMode(mode)
        #else
            self
        #endif
    }

    /// URL keyboard configuration on iOS.
    @ViewBuilder func webAddressEntry() -> some View {
        #if os(macOS)
            self
        #else
            keyboardType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
        #endif
    }

    /// Email keyboard configuration on iOS.
    @ViewBuilder func emailEntry() -> some View {
        #if os(macOS)
            self
        #else
            keyboardType(.emailAddress).textInputAutocapitalization(.never)
        #endif
    }

    /// Numeric keyboard with a Return key on iOS.
    @ViewBuilder func numberEntry() -> some View {
        #if os(macOS)
            self
        #else
            keyboardType(.numbersAndPunctuation)
        #endif
    }
}

#if os(iOS)
    /// Dismisses the keyboard so focused text fields commit pending edits before button actions run.
    func endTyping() {
        UIApplication.shared.sendAction(
            #selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
    }
#endif

/// Form row pairing a label with a styled `TextField`.
struct LabeledTextField: View {
    @Environment(\.dynamicTypeSize) private var typeSize

    /// The same for every field, so that fields below each other line up whatever their labels.
    #if os(macOS)
        private static let width: CGFloat = 280
    #else
        private static let width: CGFloat = 220
    #endif

    private let label: LocalizedStringKey
    @Binding private var text: String
    private let prompt: Text?

    init(_ label: LocalizedStringKey, text: Binding<String>, prompt: Text? = nil) {
        self.label = label
        _text = text
        self.prompt = prompt
    }

    var body: some View {
        // Stacks every field at these sizes, rather than only those with a long label.
        if typeSize.isAccessibilitySize {
            VStack(alignment: .leading, spacing: Theme.Space.m) {
                title
                field
            }
        } else {
            LabeledContent {
                field.frame(width: Self.width)
            } label: {
                title
            }
        }
    }

    private var title: some View { Text(label).accessibilityHidden(true) }

    private var field: some View {
        TextField(label, text: $text, prompt: prompt)
            .labelsHidden()
            .fieldSurface(label)
            .foregroundStyle(.dazeInk)
    }
}
