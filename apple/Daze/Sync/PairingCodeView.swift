#if os(macOS)
    import AppKit
    import DazeFFI
    import SwiftUI

    /// Displays a pairing QR code while waiting to be scanned and tracks subsequent pairing states.
    struct PairingCodeView: View {
        let model: PairingModel
        /// Confirmation text shown once pairing completes.
        let done: LocalizedStringKey

        var body: some View {
            Group {
                switch model.phase {
                case .preparing:
                    PairingProgress(text: "Generating code…")
                case .showing(let code):
                    HStack(alignment: .center, spacing: Theme.Space.xl) {
                        QRCode(text: code)
                        VStack(alignment: .leading, spacing: Theme.Space.s) {
                            Text("Or enter this code manually:")
                                .font(Theme.Typeface.note)
                                .foregroundStyle(.dazeMuted)
                            // Insert manual line breaks so Text does not hyphenate the code.
                            Text(Self.lines(of: code))
                                .font(Theme.Typeface.code)
                                .privacySensitive()
                            // Omit a Copy button so the code isn't exposed to other apps or
                            // Universal Clipboard.
                            Text("Single-use code, valid for 5 minutes. Don’t share it.")
                                .font(Theme.Typeface.note)
                                .foregroundStyle(.dazeMuted)
                            if model.isWaitingForServer {
                                Text("Can’t reach the sync server. Retrying automatically.")
                                    .font(Theme.Typeface.note)
                                    .foregroundStyle(.dazeAccent)
                            }
                        }
                        .fixedSize(horizontal: false, vertical: true)
                    }
                case .finishing:
                    PairingFinishing(model: model)
                case .done:
                    Label(done, icon: .done)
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
            // Maximum characters per line alongside the QR code without triggering automatic wrapping.
            let length = 24
            var rest = code[...]
            var lines: [Substring] = []
            while !rest.isEmpty {
                lines.append(rest.prefix(length))
                rest = rest.dropFirst(length)
            }
            return lines.joined(separator: "\n")
        }
    }
#endif
