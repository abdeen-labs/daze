import SwiftUI

/// Places a label and value horizontally, stacking them vertically at accessibility text sizes.
private struct EditorRow<Name: View, Value: View>: View {
    @Environment(\.dynamicTypeSize) private var typeSize

    @ViewBuilder let label: Name
    @ViewBuilder let value: Value

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: Theme.Space.l) {
                label.fixedSize()
                value.frame(maxWidth: .infinity, alignment: .trailing)
            }
            if typeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: Theme.Space.m) {
                    label
                    value
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }
}

/// Renders a choice pill, optionally paired with a leading row label.
struct ChoiceButtonStyle: ButtonStyle {
    let label: LocalizedStringKey?

    func makeBody(configuration: Configuration) -> some View {
        let pill = DazeButtonStyle.dazeChoice.makeBody(configuration: configuration)
        if let label {
            EditorRow { Text(label) } value: { pill }.contentShape(.rect)
        } else {
            pill
        }
    }
}

#if os(iOS)
    /// Stacked iOS editor rows separated by hairlines, with leading labels and trailing controls.
    struct EditorRows<Content: View>: View {
        @ViewBuilder let content: Content

        var body: some View {
            VStack(alignment: .leading, spacing: 0) {
                Group(subviews: content) { rows in
                    ForEach(rows) { row in
                        if row.id != rows.first?.id {
                            Rectangle().fill(.dazeLine).frame(height: 1).accessibilityHidden(true)
                        }
                        row
                            .padding(.vertical, Theme.Space.s)
                            .frame(maxWidth: .infinity, minHeight: Theme.Editor.row, alignment: .leading)
                    }
                }
            }
            .labeledContentStyle(EditorRowStyle())
        }
    }

    private struct EditorRowStyle: LabeledContentStyle {
        func makeBody(configuration: Configuration) -> some View {
            EditorRow { configuration.label } value: { configuration.content }
        }
    }

    // MARK: - Custom values

    /// Snapshot tracking state for a modal custom-value editor sheet.
    struct CustomEdit<Value: Equatable>: Equatable {
        /// Value restored if the user cancels the sheet.
        let saved: Value
        /// Initial value when the sheet opened, used to detect unsaved edits.
        let opened: Value
    }

    extension View {
        /// Presents a modal sheet to edit `value` in place while `edit` is non-nil. Canceling or
        /// dismissing restores `edit.saved`, and a non-nil `problem` blocks confirmation.
        func customPage<Value: Equatable>(
            _ title: LocalizedStringKey, editing value: Binding<Value>,
            edit: Binding<CustomEdit<Value>?>, problem: String? = nil,
            @ViewBuilder content: @escaping () -> some View
        ) -> some View {
            modifier(
                CustomPagePresenter(
                    title: title, value: value, edit: edit, problem: problem, page: content))
        }
    }

    private struct CustomPagePresenter<Value: Equatable, Page: View>: ViewModifier {
        @Environment(AppModel.self) private var model

        let title: LocalizedStringKey
        @Binding var value: Value
        @Binding var edit: CustomEdit<Value>?
        let problem: String?
        @ViewBuilder let page: () -> Page

        func body(content: Content) -> some View {
            content.sheet(isPresented: Binding { edit != nil } set: { if !$0 { cancel() } }) {
                CustomPage(
                    title: title, problem: problem, cancel: cancel, done: { edit = nil },
                    content: page)
                    .interactiveDismissDisabled(edit.map { $0.opened != value } ?? false)
                    .dazeLook(model.appearance)
            }
        }

        private func cancel() {
            guard let edit else { return }
            value = edit.saved
            self.edit = nil
        }
    }

    private struct CustomPage<Content: View>: View {
        private nonisolated enum Field { case problem }

        @State private var reveal = ProblemReveal<Field>()

        let title: LocalizedStringKey
        let problem: String?
        let cancel: () -> Void
        let done: () -> Void
        @ViewBuilder let content: () -> Content

        var body: some View {
            PhoneSheet(title, confirm: "Done", cancel: cancel, action: finish) {
                ScrollView {
                    VStack(alignment: .leading, spacing: Theme.Space.l) {
                        content()
                        if let problem { ProblemText(problem).showsProblem(of: Field.problem) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, Theme.Phone.margin)
                    .padding(.bottom, Theme.Space.l)
                }
                .fadesFormEdges()
                .reveals(reveal)
            }
            .closesKeyboard()
        }

        private func finish() {
            endTyping()
            guard let problem else { return done() }
            reveal.show(.problem)
            AccessibilityNotification.Announcement(problem).post()
        }
    }
#endif
