import SwiftUI

#if os(macOS)
    /// A page of the settings window under its title.
    struct SettingsPage<Content: View>: View {
        let title: LocalizedStringKey
        @ViewBuilder let content: Content

        init(_ title: LocalizedStringKey, @ViewBuilder content: () -> Content) {
            self.title = title
            self.content = content()
        }

        var body: some View {
            VStack(alignment: .leading, spacing: 0) {
                Text(title)
                    .font(Theme.Typeface.windowTitle)
                    .accessibilityAddTraits(.isHeader)
                    .padding(.horizontal, DazeFormStyle.margin)
                    .frame(maxWidth: .infinity, minHeight: 78, alignment: .leading)
                    .movesWindow()
                content
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            }
        }
    }

    /// Rows of which one is open beside them. Up and Down move between them.
    struct SideList<Value: Hashable, Rows: View>: View {
        static var width: CGFloat { 224 }

        let label: LocalizedStringKey
        @Binding var selection: Value?
        /// Every row's value, from top to bottom.
        let values: [Value]
        @ViewBuilder let rows: Rows

        var body: some View {
            ScrollView {
                VStack(alignment: .leading, spacing: 1) { rows }
                    .padding(.horizontal, Theme.Space.xl)
                    .padding(.bottom, Theme.Space.l)
            }
            .scrollBounceBehavior(.basedOnSize)
            .focusRing(.rect(cornerRadius: Theme.Radius.panel))
            .focusable(interactions: .activate)
            .onMoveCommand { direction in
                switch direction {
                case .up: step(-1)
                case .down: step(1)
                default: break
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(label)
        }

        private func step(_ offset: Int) {
            guard let selection, let index = values.firstIndex(of: selection),
                values.indices.contains(index + offset)
            else { return }
            self.selection = values[index + offset]
        }
    }

    /// The heading above some rows of a `SideList`.
    struct SideHeading: View {
        let title: String

        var body: some View {
            Text(title)
                .font(Theme.Typeface.note)
                .foregroundStyle(.dazeMuted)
                .lineLimit(1)
                .truncationMode(.middle)
                .padding(.horizontal, 12)
                .padding(.top, Theme.Space.l)
                .padding(.bottom, Theme.Space.xs)
                .accessibilityAddTraits(.isHeader)
        }
    }
#endif

/// A row that opens something, as a pill that is filled while it is open.
struct SideRowStyle: ButtonStyle {
    var isSelected = false
    /// On the tinted side of a window.
    var isOnTint = false

    func makeBody(configuration: Configuration) -> some View {
        Row(configuration: configuration, style: self)
    }

    private struct Row: View {
        @State private var isHovered = false

        let configuration: Configuration
        let style: SideRowStyle

        var body: some View {
            configuration.label
                .labelStyle(SideLabelStyle())
                .font(style.isSelected ? Theme.Typeface.strong : Theme.Typeface.body)
                .foregroundStyle(.dazeInk)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 12)
                .frame(minHeight: Theme.Control.height)
                .background {
                    if style.isSelected {
                        Pill().fill(style.isOnTint ? .dazeTodayHighlight : .dazeLane)
                    } else if isHovered || configuration.isPressed {
                        Pill().fill(.dazeInk.opacity(configuration.isPressed ? 0.09 : 0.045))
                    }
                }
                .contentShape(Pill())
                .onHover { isHovered = $0 }
        }
    }
}

private struct SideLabelStyle: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 10) {
            configuration.icon
            configuration.title
        }
    }
}

/// A form line that opens another page.
struct LinkLine<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        HStack(spacing: Theme.Space.m) {
            content
            Spacer(minLength: 0)
            Icon(.right, size: 16).foregroundStyle(.dazeMuted)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(.rect)
    }
}

/// Something in settings that needs attention.
struct SettingsWarning: View {
    let message: Text

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.m) {
            Icon(.warning, size: 16).foregroundStyle(.dazeDanger)
            message.fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }
}

/// What a page says when it has nothing to show.
struct EmptyPage<Actions: View>: View {
    let title: LocalizedStringKey
    let icon: DazeIcon
    var message: Text?
    @ViewBuilder let actions: Actions

    init(
        _ title: LocalizedStringKey, icon: DazeIcon, message: Text? = nil,
        @ViewBuilder actions: () -> Actions = { EmptyView() }
    ) {
        self.title = title
        self.icon = icon
        self.message = message
        self.actions = actions()
    }

    var body: some View {
        VStack(spacing: Theme.Space.m) {
            Icon(icon, size: 26)
                .foregroundStyle(.dazeAccent)
                .frame(width: 60, height: 60)
                .background(.dazeToday, in: .circle)
                .padding(.bottom, Theme.Space.s)
            Text(title)
                .font(Theme.Typeface.page)
                .multilineTextAlignment(.center)
                .accessibilityAddTraits(.isHeader)
            if let message {
                message
                    .foregroundStyle(.dazeMuted)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: 380)
            }
            VStack(spacing: Theme.Space.m) { actions }
                .padding(.top, Theme.Space.m)
        }
        .padding(Theme.Space.xxl)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// Asks for a new name.
private struct RenameCard: View {
    @FocusState private var isTyping: Bool

    let title: LocalizedStringKey
    @Binding var name: String
    let note: Text?
    let cancel: () -> Void
    let rename: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.l) {
            Text(title)
                .font(Theme.Typeface.page)
                .accessibilityAddTraits(.isHeader)
            TextField("Name", text: $name)
                .labelsHidden()
                .focused($isTyping)
                .fieldSurface("Name")
                .onSubmit { if canRename { rename() } }
            if let note { FormNote(note) }
            HStack(spacing: Theme.Space.s) {
                Spacer()
                Button("Cancel", role: .cancel, action: cancel)
                    .buttonStyle(.dazeQuiet)
                Button("Rename", action: rename)
                    .buttonStyle(.dazePrimary)
                    .disabled(!canRename)
            }
        }
        .padding(Theme.Editor.padding)
        .frame(width: 340)
        .background(.dazeCard)
        .onAppear { isTyping = true }
        .onKeyPress(.escape) {
            cancel()
            return .handled
        }
    }

    private var canRename: Bool { !name.allSatisfy(\.isWhitespace) }
}

extension View {
    /// Shows a card that changes a name. `cancel` puts the old one back.
    func renameCard(
        _ title: LocalizedStringKey, isPresented: Binding<Bool>, name: Binding<String>,
        note: Text? = nil, cancel: @escaping () -> Void = {}, rename: @escaping () -> Void
    ) -> some View {
        centerCard(
            isPresented: Binding(get: { isPresented.wrappedValue }) { isShown in
                // A click outside is a cancel too.
                if !isShown { cancel() }
                isPresented.wrappedValue = isShown
            }
        ) {
            RenameCard(title: title, name: name, note: note) {
                cancel()
                isPresented.wrappedValue = false
            } rename: {
                isPresented.wrappedValue = false
                rename()
            }
        }
    }

    /// What every sheet needs at its root: a place for its menus, and Daze's background.
    func dazeSheet() -> some View {
        floatingHost()
            .background { Rectangle().fill(.dazeCard).ignoresSafeArea() }
            .presentationBackground(.dazeCard)
    }
}
