import SwiftUI
import UniformTypeIdentifiers

/// Copies text that holds a key, and says so for a moment.
struct CopySecretButton: View {
    @State private var copies = 0
    @State private var isCopied = false

    private let title: LocalizedStringKey
    private let text: String
    private let kind: ControlKind

    init(_ title: LocalizedStringKey, text: String, kind: ControlKind = .primary) {
        self.title = title
        self.text = text
        self.kind = kind
    }

    var body: some View {
        Button(isCopied ? "Copied" : title) {
            Self.copy(text)
            copies += 1
        }
        .buttonStyle(DazeButtonStyle(kind: kind, size: .small))
        .task(id: copies) {
            guard copies > 0 else { return }
            isCopied = true
            try? await Task.sleep(for: .seconds(2))
            if !Task.isCancelled { isCopied = false }
        }
    }

    /// The text stays on this device instead of going to the user's other ones, and an iPhone
    /// forgets it soon.
    private static func copy(_ text: String) {
        #if os(macOS)
            NSPasteboard.general.copySecret(text)
        #else
            UIPasteboard.general.setItems(
                [[UTType.utf8PlainText.identifier: text]],
                options: [.localOnly: true, .expirationDate: Date.now.addingTimeInterval(600)])
        #endif
    }
}

#if os(macOS)
    extension NSPasteboard {
        /// Clipboard managers that respect the mark don't keep the text.
        func copySecret(_ text: String) {
            prepareForNewContents(with: .currentHostOnly)
            setString(text, forType: .string)
            setString("", forType: PasteboardType("org.nspasteboard.ConcealedType"))
        }
    }
#endif
