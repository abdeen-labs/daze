import SwiftUI

/// A field with its label in front: in columns the whole editor shares on the Mac, and as a row
/// of the form on iPhone, without the symbol. The control in it has the same label for VoiceOver.
struct EditorRow<Content: View>: View {
    let label: LocalizedStringKey
    let systemImage: String?
    let alignment: VerticalAlignment
    @ViewBuilder let content: Content

    init(
        _ label: LocalizedStringKey, systemImage: String? = nil,
        alignment: VerticalAlignment = .center, @ViewBuilder content: () -> Content
    ) {
        self.label = label
        self.systemImage = systemImage
        self.alignment = alignment
        self.content = content()
    }

    #if os(macOS)
        var body: some View {
            HStack(alignment: alignment, spacing: Theme.Space.m) {
                HStack(spacing: Theme.Space.m) {
                    ZStack {
                        if let systemImage { Image(systemName: systemImage) }
                    }
                    .frame(width: Theme.Editor.iconColumn)
                    Text(label)
                        .frame(width: Theme.Editor.labelColumn, alignment: .leading)
                }
                .foregroundStyle(.secondary)
                .frame(minHeight: Theme.Editor.rowHeight)
                .accessibilityHidden(true)
                content
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(minHeight: Theme.Editor.rowHeight)
        }
    #else
        var body: some View {
            LabeledContent {
                content
            } label: {
                Text(label).accessibilityHidden(true)
            }
        }
    #endif
}

/// A row that is one menu. On iPhone the whole row opens it, as in any form there.
struct EditorChoiceRow<Value: Hashable, Choices: View>: View {
    let label: LocalizedStringKey
    let systemImage: String?
    @Binding var selection: Value
    /// The current choice in words.
    let current: Text
    /// The color of the current choice, where it has one.
    let swatch: Color?
    /// What the menu is for, where its label doesn't say.
    let help: LocalizedStringKey?
    @ViewBuilder let choices: Choices

    init(
        _ label: LocalizedStringKey, systemImage: String? = nil, selection: Binding<Value>,
        current: Text, swatch: Color? = nil, help: LocalizedStringKey? = nil,
        @ViewBuilder choices: () -> Choices
    ) {
        self.label = label
        self.systemImage = systemImage
        _selection = selection
        self.current = current
        self.swatch = swatch
        self.help = help
        self.choices = choices()
    }

    var body: some View {
        #if os(macOS)
            EditorRow(label, systemImage: systemImage) { helped(menu) }
        #else
            helped(menu)
        #endif
    }

    private var menu: some View {
        #if os(macOS)
            ChoiceMenu(label, selection: $selection, current: current, swatch: swatch) { choices }
        #else
            FormPicker(label, selection: $selection, current: current, swatch: swatch) { choices }
        #endif
    }

    @ViewBuilder private func helped(_ menu: some View) -> some View {
        if let help { menu.help(help) } else { menu }
    }
}

/// Words that belong to the field above them.
struct EditorNote<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xs) { content }
            #if os(macOS)
                .padding(
                    .leading,
                    Theme.Editor.iconColumn + Theme.Editor.labelColumn + 3 * Theme.Space.m)
            #endif
    }
}

#if os(macOS)
    struct EditorGroupLine: View {
        var body: some View {
            Rectangle()
                .fill(.gridRow)
                .frame(height: Theme.Space.hairline)
                .padding(.vertical, Theme.Space.m)
        }
    }
#endif
