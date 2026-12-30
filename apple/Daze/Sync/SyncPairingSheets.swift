#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Shows a QR code on macOS for an existing iPhone to scan and add this Mac.
    struct JoinAccountSheet: View {
        @Environment(\.dismiss) private var dismiss
        @State private var name: String
        @State private var pairing: PairingModel?

        let sync: SyncModel

        init(sync: SyncModel) {
            self.sync = sync
            name = sync.suggestedName
        }

        var body: some View {
            if let pairing {
                PairingSheet(
                    title: "Scan with your iPhone",
                    instructions:
                        "On an iPhone already synced with your account, open Daze > Settings > Sync, tap Add Mac, and scan this code.",
                    done: "Mac added to your account.", model: pairing)
            } else {
                SyncSheetFrame(title: "Join account") {
                    Text(
                        "Requires an iPhone already synced with your account. If you only have another Mac, sign in with your recovery key instead."
                    )
                    .fixedSize(horizontal: false, vertical: true)
                    VStack(alignment: .leading, spacing: Theme.Space.xs) {
                        Text("Device name")
                        TextField("", text: $name).fieldSurface("Device name")
                    }
                    SheetActions(
                        confirm: "Show code", canConfirm: !name.allSatisfy(\.isWhitespace),
                        cancel: { dismiss() }
                    ) {
                        pairing = PairingModel(.joinAccount) { [sync, name] in
                            try await sync.joiningCode(name: name)
                        }
                    }
                }
            }
        }
    }

    /// Shows an invite QR code on macOS for a new iPhone to scan.
    struct AddPhoneSheet: View {
        @State private var pairing: PairingModel

        let sync: SyncModel

        init(sync: SyncModel) {
            self.sync = sync
            pairing = PairingModel(.addPhone) { try await sync.invite() }
        }

        var body: some View {
            PairingSheet(
                title: "Add iPhone",
                instructions:
                    "Open Daze on your iPhone, tap Join, and scan this code. The iPhone will receive all synced account data.",
                done: "iPhone added to your account.", model: pairing
            )
            .onDisappear { Task { await sync.loadDevices() } }
        }
    }

    /// Displays an active pairing code until the sheet is dismissed, which cancels the code.
    struct PairingSheet: View {
        @Environment(\.dismiss) private var dismiss
        /// Incremented to request a new pairing code.
        @State private var attempt = 0

        let title: LocalizedStringKey
        let instructions: LocalizedStringKey
        let done: LocalizedStringKey
        let model: PairingModel

        var body: some View {
            SyncSheetFrame(title: title) {
                if isWaiting {
                    Text(instructions).fixedSize(horizontal: false, vertical: true)
                }
                PairingCodeView(model: model, done: done)
                HStack {
                    Spacer()
                    if case .failed = model.phase {
                        Button("New code") { attempt += 1 }
                            .buttonStyle(.dazeSecondary)
                    }
                    if isWaiting {
                        Button("Cancel") { dismiss() }
                            .buttonStyle(.dazeSecondary)
                            .keyboardShortcut(.cancelAction)
                    } else {
                        Button("Done") { dismiss() }
                            .buttonStyle(.dazePrimary)
                            .keyboardShortcut(.defaultAction)
                    }
                }
            }
            .task(id: attempt) { await model.run() }
        }

        private var isWaiting: Bool {
            switch model.phase {
            case .preparing, .showing, .finishing: true
            case .done, .failed: false
            }
        }
    }
#endif
