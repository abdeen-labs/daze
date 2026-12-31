import SwiftUI

/// Editor controls for attaching links to files and removing them.
struct AttachmentFields: View {
    @FocusState private var isLinkFocused: Bool

    @Bindable var form: EventForm
    let isNew: Bool

    var body: some View {
        let problem = form.problem(in: .attachments)
        VStack(alignment: .leading, spacing: Theme.Space.s) {
            ForEach(form.attachments.items) { item in
                AttachmentRow(item: item) {
                    Theme.Motion.run { form.attachments.remove(item.id) }
                }
            }
            VStack(alignment: .leading, spacing: Theme.Space.s) {
                TextField(
                    "Link to a file", text: $form.attachments.newLink,
                    prompt: Text("Paste a link to a file")
                )
                .webAddressEntry()
                .focused($isLinkFocused)
                .onSubmit(add)
                .fieldSurface("Link to a file", isInvalid: problem != nil)
                .focusedWhenOpened(isNew)
                if let problem { ProblemText(problem) }
            }
            .showsProblem(of: EventForm.Field.attachments)
            if form.attachments.hasTyped {
                HStack(spacing: Theme.Space.s) {
                    TextField(
                        "Attachment name", text: $form.attachments.newName,
                        prompt: Text("Name (optional)")
                    )
                    .onSubmit(add)
                    .fieldSurface("Attachment name")
                    Button("Add", action: add)
                        .buttonStyle(.dazeSecondary)
                        .accessibilityLabel("Add attachment")
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Attachments")
    }

    /// Return in an empty field does nothing.
    private func add() {
        guard form.attachments.hasTyped else { return }
        Theme.Motion.run { _ = form.attachments.add() }
        // Ready for the next link, or for correcting this one.
        isLinkFocused = true
        if let problem = form.problem(in: .attachments) {
            AccessibilityNotification.Announcement(problem).post()
        }
    }
}

private struct AttachmentRow: View {
    let item: AttachmentEdits.Item
    let remove: () -> Void

    var body: some View {
        HStack(spacing: Theme.Space.s) {
            AttachmentName(item: item)
            Spacer(minLength: 0)
            Button("Remove \(item.name)", icon: .close, action: remove)
                .buttonStyle(.dazeSmallIcon)
                .help("Remove attachment")
        }
        .frame(minHeight: Theme.Control.fieldHeight)
    }
}

/// The attachments of an event whose calendar or kind doesn't let Daze change them.
struct AttachmentLinks: View {
    let items: [AttachmentEdits.Item]

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.s) {
            ForEach(items) { AttachmentName(item: $0) }
        }
        .padding(.top, 9)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Attachments")
    }
}

private struct AttachmentName: View {
    let item: AttachmentEdits.Item

    var body: some View {
        Group {
            if let url = item.url {
                // A link centers wrapped lines unless its label says otherwise.
                Link(destination: url) {
                    Text(item.name).underline().multilineTextAlignment(.leading)
                }
                .help(url.absoluteString)
            } else {
                Text(item.name)
            }
        }
        .lineLimit(2)
        .truncationMode(.middle)
    }
}
