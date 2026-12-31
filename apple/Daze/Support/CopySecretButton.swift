import SwiftUI
import UniformTypeIdentifiers

/// Copies sensitive text to the clipboard and briefly confirms the action.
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

    /// Copies text to the local pasteboard only (excluded from Universal Clipboard);
    /// on iOS, expires after 10 minutes.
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
        /// Copies text as host-only and marks it with `org.nspasteboard.ConcealedType` so compliant clipboard managers ignore it.
        func copySecret(_ text: String) {
            prepareForNewContents(with: .currentHostOnly)
            setString(text, forType: .string)
            setString("", forType: PasteboardType("org.nspasteboard.ConcealedType"))
        }
    }
#endif
