#if os(macOS)
    import AppKit
    import DazeFFI
    import SwiftUI

    /// A pairing code while it waits to be scanned, and what comes after. The surrounding sheet has
    /// the instructions and the buttons.
    struct PairingCodeView: View {
        let model: PairingModel
        /// What to say once the other device is in.
        let done: LocalizedStringKey

        var body: some View {
            Group {
                switch model.phase {
                case .preparing:
                    PairingProgress(text: "Making a code…")
                case .showing(let code):
                    HStack(alignment: .center, spacing: Theme.Space.xl) {
                        QRCode(text: code)
                        VStack(alignment: .leading, spacing: Theme.Space.s) {
                            Text("If it can’t be scanned, enter this instead:")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                            // In lines of its own: Text would break it with hyphens, which aren't
                            // part of it.
                            Text(Self.lines(of: code))
                                .font(.caption.monospaced())
                                .privacySensitive()
                            // No Copy button: the clipboard is shared with other apps and,
                            // through Universal Clipboard, with other devices.
                            Text("The code works once, for five minutes. Don’t send it to anyone.")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                            if model.isWaitingForServer {
                                Text(
                                    "The sync server can’t be reached right now. Daze keeps trying."
                                )
                                .font(.caption)
                                .foregroundStyle(.dazeAccentInk)
                            }
                        }
                        .fixedSize(horizontal: false, vertical: true)
                    }
                case .finishing:
                    PairingFinishing(model: model)
                case .done:
                    Label(done, systemImage: "checkmark.circle")
                        .frame(maxWidth: .infinity)
                case .failed(let failure):
                    PairingFailure(failure: failure)
                }
            }
            .frame(minHeight: hasFailed ? nil : 248)
        }

        private var hasFailed: Bool {
            if case .failed = model.phase { true } else { false }
        }

        private static func lines(of code: String) -> String {
            var rest = code[...]
            var lines: [Substring] = []
            while !rest.isEmpty {
                lines.append(rest.prefix(28))
                rest = rest.dropFirst(28)
            }
            return lines.joined(separator: "\n")
        }
    }
#endif
