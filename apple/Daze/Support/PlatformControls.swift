import SwiftUI

/// Controls that read as one phrase, such as “15 minutes before”. One line on the Mac; on
/// iPhone it wraps, because there the phrase may not fit, above all with large text.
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

/// A menu in a form, with its label in front. The system's on both platforms, until iPhone's
/// text is so large that the system would cut the choice short: then the choice goes on lines of
/// its own. On iPhone the whole row opens the menu, and VoiceOver reads it as one button.
struct FormPicker<Value: Hashable, Choices: View>: View {
    #if os(iOS)
        @Environment(\.dynamicTypeSize) private var typeSize
    #endif

    let label: LocalizedStringKey
    /// More about the choice, under the label.
    let note: Text?
    @Binding var selection: Value
    /// The current choice in words.
    let current: Text
    /// The color of the current choice, for when the system doesn't draw the choice itself.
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
                    // The menu reaches into the margins the form puts around a row.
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

/// A menu among the words of a `ControlRow`. The system's on the Mac; on iPhone one that wraps a
/// choice too long for its line.
struct PhrasePicker<Value: Hashable, Choices: View>: View {
    let label: LocalizedStringKey
    @Binding var selection: Value
    /// The current choice in words.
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

/// Puts views next to each other and starts a new line when the next one doesn't fit.
nonisolated struct WrappingLine: Layout {
    /// Set on a view that takes whatever is left of its line, such as a text field.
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

/// Words in a list between the controls that act on them, one before and some after. On one line,
/// until iPhone's text is so large that the controls would leave the words a few letters: then
/// the words have the whole width, and the controls a line below.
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

/// Words with the buttons that act on them: beside each other on the Mac, and below the
/// words on iPhone.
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
    /// Takes the rest of its line in a `ControlRow` on iPhone.
    func fillsControlRow() -> some View {
        layoutValue(key: WrappingLine.FillsLine.self, value: true)
    }

    // Daze's own buttons, menus and switch are sized for a pointer. On iPhone these give the
    // system's, which are large enough to touch.

    /// A button among the fields of a form or sheet. A row of its own on iPhone.
    @ViewBuilder func formButtonStyle(small: Bool = false) -> some View {
        #if os(macOS)
            buttonStyle(DazeButtonStyle(kind: .secondary, size: small ? .small : .regular))
        #else
            self
        #endif
    }

    /// The one thing a page is for.
    @ViewBuilder func mainButtonStyle() -> some View {
        #if os(macOS)
            buttonStyle(.dazePrimary)
        #else
            buttonStyle(.borderedProminent).tint(.dazeAccent)
        #endif
    }

    /// Buttons in a row of a list. On iPhone the whole row would press each of them otherwise.
    @ViewBuilder func rowButtons() -> some View {
        #if os(macOS)
            self
        #else
            buttonStyle(.bordered)
        #endif
    }

    /// A field in a sheet that isn't a form, where iPhone draws nothing around it.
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

    /// Letters and digits that are copied from somewhere: nothing corrects them, and iPhone's
    /// keyboard starts with capitals.
    @ViewBuilder func codeEntry() -> some View {
        #if os(macOS)
            autocorrectionDisabled()
        #else
            keyboardType(.asciiCapable)
                .textInputAutocapitalization(.characters)
                .autocorrectionDisabled()
        #endif
    }

    /// A small symbol without words, such as the one that removes a row.
    @ViewBuilder func iconButtonStyle() -> some View {
        #if os(macOS)
            buttonStyle(DazeButtonStyle(kind: .quiet, size: .small, isIcon: true))
        #else
            labelStyle(.iconOnly).buttonStyle(.borderless)
        #endif
    }

    /// A menu that adds one of several things.
    @ViewBuilder func addMenuStyle() -> some View {
        #if os(macOS)
            menuStyle(.button)
                .menuIndicator(.hidden)
                .buttonStyle(DazeButtonStyle(kind: .secondary, opensChoices: true))
        #else
            self
        #endif
    }

    /// A button under a menu in the event editor, in line with it.
    @ViewBuilder func editorButtonStyle() -> some View {
        #if os(macOS)
            buttonStyle(.dazeQuiet).padding(.leading, -Theme.Space.l)
        #else
            buttonStyle(.borderless)
        #endif
    }

    /// Moves a menu's words, rather than its edge, in line with what is above.
    @ViewBuilder func menuOutdent() -> some View {
        #if os(macOS)
            padding(.leading, -Theme.Space.m)
        #else
            self
        #endif
    }

    /// The switch in an `EditorRow`, which shows the label itself.
    @ViewBuilder func editorSwitchStyle() -> some View {
        #if os(macOS)
            toggleStyle(.dazeSwitch)
        #else
            toggleStyle(.switch).labelsHidden()
        #endif
    }

    /// A menu's choice with a `MenuPicture`, read as its name alone and not as a picture.
    @ViewBuilder func readsAsMenuChoice(_ name: String) -> some View {
        #if os(macOS)
            self
        #else
            accessibilityElement(children: .ignore)
                .accessibilityLabel(name)
                .accessibilityRemoveTraits(.isImage)
        #endif
    }

    /// A menu among other controls: as wide as its words, and on iPhone no wider than its line.
    @ViewBuilder func menuWidth() -> some View {
        #if os(macOS)
            fixedSize()
        #else
            self
        #endif
    }

    /// A menu as wide as its choice on the Mac, where that fits. On iPhone the choice wraps.
    @ViewBuilder func fitsOneLineOnMac(_ fits: Bool) -> some View {
        #if os(macOS)
            fixedSize(horizontal: fits, vertical: true)
        #else
            fixedSize(horizontal: false, vertical: true)
        #endif
    }

    /// One line on the Mac, where the pointer shows the rest. On iPhone it wraps.
    @ViewBuilder func shortenedOnMac(_ mode: Text.TruncationMode = .tail) -> some View {
        #if os(macOS)
            lineLimit(1).truncationMode(mode)
        #else
            self
        #endif
    }

    /// A button that looks like a link in text.
    @ViewBuilder func linkButtonStyle() -> some View {
        #if os(macOS)
            buttonStyle(.link)
        #else
            buttonStyle(.borderless)
        #endif
    }

    /// A checkbox on the Mac. The iPhone has only switches.
    @ViewBuilder func checkboxStyle() -> some View {
        #if os(macOS)
            toggleStyle(.checkbox)
        #else
            toggleStyle(.switch)
        #endif
    }

    /// The keyboard for a web address. Nothing on the Mac, which has one keyboard.
    @ViewBuilder func webAddressEntry() -> some View {
        #if os(macOS)
            self
        #else
            keyboardType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
        #endif
    }

    /// The keyboard for an email address.
    @ViewBuilder func emailEntry() -> some View {
        #if os(macOS)
            self
        #else
            keyboardType(.emailAddress).textInputAutocapitalization(.never)
        #endif
    }

    /// A keyboard that starts with digits and, unlike the number pad, has a Return key.
    @ViewBuilder func numberEntry() -> some View {
        #if os(macOS)
            self
        #else
            keyboardType(.numbersAndPunctuation)
        #endif
    }
}

/// A form's text field. A field on iPhone shows no label of its own, so it gets one beside it.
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

/// A picture beside the words of a menu's choice.
enum MenuPicture {
    /// Empty space at the sides of the picture itself. The iPhone's menu picker sets the current
    /// choice's picture right against its words and lays out nothing else that could part them.
    static var sideSpace: CGFloat {
        #if os(macOS)
            0
        #else
            Theme.Space.s
        #endif
    }

    /// The picture's own label. The iPhone takes a drawn picture without one for decoration, and
    /// then hides from VoiceOver the choice it is in, and the whole menu while that is chosen.
    static func label(_ name: String) -> Text? {
        #if os(macOS)
            nil
        #else
            Text(name)
        #endif
    }
}
