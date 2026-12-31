import SwiftUI

/// Editor controls for adding and removing file link attachments.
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

    /// Submits the pending attachment; no-op when both input fields are empty.
    private func add() {
        guard form.attachments.hasTyped else { return }
        Theme.Motion.run { _ = form.attachments.add() }
        // Keep focus in the link field to allow entering another link or fixing a validation error.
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

/// Read-only list of file link attachments for events that do not support editing attachments.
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
                // SwiftUI Link centers wrapped text by default; explicitly left-align multiline labels.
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
