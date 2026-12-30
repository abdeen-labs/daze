import SwiftUI

/// Horizontal control group on macOS; wraps across lines on iOS (especially at large text sizes).
struct ControlRow<Content: View>: View {
    var spacing: CGFloat = Theme.Space.s
    @ViewBuilder let content: Content

    var body: some View {
        #if os(macOS)
            HStack(spacing: spacing) { content }
        #else
            WrappingLine(spacing: spacing) { content }
        #endif
    }
}

/// Form picker that falls back to a wrapping multiline menu at iOS accessibility text sizes.
struct FormPicker<Value: Hashable, Choices: View>: View {
    #if os(iOS)
        @Environment(\.dynamicTypeSize) private var typeSize
    #endif

    let label: LocalizedStringKey
    /// Optional secondary note shown below the label.
    let note: Text?
    @Binding var selection: Value
    /// Text for the currently selected value.
    let current: Text
    /// Optional swatch color for the selected value when rendering a custom menu label.
    let swatch: Color?
    @ViewBuilder let choices: Choices

    init(
        _ label: LocalizedStringKey, note: Text? = nil, selection: Binding<Value>, current: Text,
        swatch: Color? = nil, @ViewBuilder choices: () -> Choices
    ) {
        self.label = label
        self.note = note
        _selection = selection
        self.current = current
        self.swatch = swatch
        self.choices = choices()
    }

    var body: some View {
        #if os(iOS)
            if typeSize.isAccessibilitySize {
                Menu {
                    Picker(label, selection: $selection) { choices }
                        .pickerStyle(.inline)
                        .labelsHidden()
                } label: {
                    LabeledContent {
                        ChoiceWords(current: current, swatch: swatch).foregroundStyle(.tint)
                    } label: {
                        words
                            .multilineTextAlignment(.leading)
                            .foregroundStyle(Color.primary)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    // Extend the tap target into the form row's padding.
                    .padding(Theme.Space.xl)
                    .contentShape(.rect)
                }
                .padding(-Theme.Space.xl)
            } else {
                picker
            }
        #else
            picker
        #endif
    }

    private var picker: some View {
        Picker(selection: $selection) { choices } label: { words }
    }

    @ViewBuilder private var words: some View {
        Text(label)
        if let note { note }
    }
}

/// Inline picker used inside a `ControlRow`; uses a wrapping `ChoiceMenu` on iOS.
struct PhrasePicker<Value: Hashable, Choices: View>: View {
    let label: LocalizedStringKey
    @Binding var selection: Value
    /// Text for the currently selected value.
    let current: Text
    @ViewBuilder let choices: Choices

    init(
        _ label: LocalizedStringKey, selection: Binding<Value>, current: Text,
        @ViewBuilder choices: () -> Choices
    ) {
        self.label = label
        _selection = selection
        self.current = current
        self.choices = choices()
    }

    var body: some View {
        #if os(macOS)
            Picker(label, selection: $selection) { choices }
                .labelsHidden()
                .fixedSize()
        #else
            ChoiceMenu(label, selection: $selection, current: current) { choices }
        #endif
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
                    .buttonStyle(.bordered)
            }
        #endif
    }
}

extension View {
    /// Expands to fill remaining width on its line inside a `ControlRow` on iOS.
    func fillsControlRow() -> some View {
        layoutValue(key: WrappingLine.FillsLine.self, value: true)
    }

    // Custom macOS controls are pointer-sized; on iOS use touch-sized system styles.

    /// Secondary button style for forms and sheets.
    @ViewBuilder func formButtonStyle(small: Bool = false) -> some View {
        #if os(macOS)
            buttonStyle(DazeButtonStyle(kind: .secondary, size: small ? .small : .regular))
        #else
            self
        #endif
    }

    /// Primary action button style.
    @ViewBuilder func mainButtonStyle() -> some View {
        #if os(macOS)
            buttonStyle(.dazePrimary)
        #else
            buttonStyle(.borderedProminent).tint(.dazeAccent)
        #endif
    }

    /// Isolates button tap targets inside list rows on iOS.
    @ViewBuilder func rowButtons() -> some View {
        #if os(macOS)
            self
        #else
            buttonStyle(.bordered)
        #endif
    }

    /// Styled text field for non-form sheets.
    @ViewBuilder func sheetField(_ label: LocalizedStringKey) -> some View {
        #if os(macOS)
            fieldSurface(label)
        #else
            textFieldStyle(.plain)
                .padding(Theme.Space.l)
                .background(.fill.tertiary, in: .rect(cornerRadius: Theme.Radius.control))
                .accessibilityLabel(label)
        #endif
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

    /// Icon-only button style.
    @ViewBuilder func iconButtonStyle() -> some View {
        #if os(macOS)
            buttonStyle(DazeButtonStyle(kind: .quiet, size: .small, isIcon: true))
        #else
            labelStyle(.iconOnly).buttonStyle(.borderless)
        #endif
    }

    /// Style for menus that add items.
    @ViewBuilder func addMenuStyle() -> some View {
        #if os(macOS)
            menuStyle(.button)
                .menuIndicator(.hidden)
                .buttonStyle(DazeButtonStyle(kind: .secondary, opensChoices: true))
        #else
            self
        #endif
    }

    /// Quiet button aligned under an editor menu.
    @ViewBuilder func editorButtonStyle() -> some View {
        #if os(macOS)
            buttonStyle(.dazeQuiet).padding(.leading, -Theme.Space.l)
        #else
            buttonStyle(.borderless)
        #endif
    }

    /// Outdents a macOS menu so its label aligns with surrounding text.
    @ViewBuilder func menuOutdent() -> some View {
        #if os(macOS)
            padding(.leading, -Theme.Space.m)
        #else
            self
        #endif
    }

    /// Switch style for an `EditorRow`, which renders its own label.
    @ViewBuilder func editorSwitchStyle() -> some View {
        #if os(macOS)
            toggleStyle(.dazeSwitch)
        #else
            toggleStyle(.switch).labelsHidden()
        #endif
    }

    /// Presents a menu item with an icon as a single text element to VoiceOver on iOS.
    @ViewBuilder func readsAsMenuChoice(_ name: String) -> some View {
        #if os(macOS)
            self
        #else
            accessibilityElement(children: .ignore)
                .accessibilityLabel(name)
                .accessibilityRemoveTraits(.isImage)
        #endif
    }

    /// Uses intrinsic width on macOS while allowing wrapping on iOS.
    @ViewBuilder func menuWidth() -> some View {
        #if os(macOS)
            fixedSize()
        #else
            self
        #endif
    }

    /// Optionally fixes horizontal size on macOS while always allowing wrapping on iOS.
    @ViewBuilder func fitsOneLineOnMac(_ fits: Bool) -> some View {
        #if os(macOS)
            fixedSize(horizontal: fits, vertical: true)
        #else
            fixedSize(horizontal: false, vertical: true)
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

    /// Link-styled button.
    @ViewBuilder func linkButtonStyle() -> some View {
        #if os(macOS)
            buttonStyle(.link)
        #else
            buttonStyle(.borderless)
        #endif
    }

    /// Checkbox on macOS, switch on iOS.
    @ViewBuilder func checkboxStyle() -> some View {
        #if os(macOS)
            toggleStyle(.checkbox)
        #else
            toggleStyle(.switch)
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

/// Form text field that pairs with `LabeledContent` on iOS.
struct LabeledTextField: View {
    private let label: LocalizedStringKey
    @Binding private var text: String
    private let prompt: Text?

    init(_ label: LocalizedStringKey, text: Binding<String>, prompt: Text? = nil) {
        self.label = label
        _text = text
        self.prompt = prompt
    }

    var body: some View {
        #if os(macOS)
            TextField(label, text: $text, prompt: prompt)
        #else
            LabeledContent(label) {
                TextField(label, text: $text, prompt: prompt)
                    .multilineTextAlignment(.trailing)
            }
        #endif
    }
}

/// Layout and VoiceOver helpers for icons inside menu items.
enum MenuPicture {
    /// Horizontal padding around custom menu item images on iOS to separate them from adjacent text.
    static var sideSpace: CGFloat {
        #if os(macOS)
            0
        #else
            Theme.Space.s
        #endif
    }

    /// Explicit accessibility label for custom menu images on iOS so VoiceOver does not hide the choice.
    static func label(_ name: String) -> Text? {
        #if os(macOS)
            nil
        #else
            Text(name)
        #endif
    }
}
