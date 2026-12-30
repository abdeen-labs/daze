#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Lets this Mac into the account of an iPhone, which scans the code shown here.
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
                    title: "Scan This Code With Your iPhone",
                    instructions:
                        "On an iPhone that’s in your account, open Daze, go to Settings > Sync, choose to add a Mac, and scan this code.",
                    done: "This Mac is in your account.", model: pairing)
            } else {
                SyncSheetFrame(title: "Join Your Account") {
                    Text(
                        "You need an iPhone that’s already in the account. It scans a code on this Mac and lets it in. If you have only another Mac, use your recovery key instead."
                    )
                    .fixedSize(horizontal: false, vertical: true)
                    VStack(alignment: .leading, spacing: Theme.Space.xs) {
                        Text("Name of this Mac")
                        TextField("", text: $name).fieldSurface("Name of this Mac")
                    }
                    SheetActions(
                        confirm: "Show Code", canConfirm: !name.allSatisfy(\.isWhitespace),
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

    /// Lets an iPhone into the account. It scans the code shown here.
    struct AddPhoneSheet: View {
        @State private var pairing: PairingModel

        let sync: SyncModel

        init(sync: SyncModel) {
            self.sync = sync
            pairing = PairingModel(.addPhone) { try await sync.invite() }
        }

        var body: some View {
            PairingSheet(
                title: "Add an iPhone",
                instructions:
                    "Open Daze on the iPhone, choose to join an account, and scan this code. The iPhone then gets everything that’s in your account.",
                done: "The iPhone is in your account.", model: pairing
            )
            .onDisappear { Task { await sync.loadDevices() } }
        }
    }

    /// A code on the screen for as long as the sheet is open. Closing it takes the code back.
    struct PairingSheet: View {
        @Environment(\.dismiss) private var dismiss
        /// Goes up for every new code.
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
                        Button("New Code") { attempt += 1 }
                            .formButtonStyle()
                    }
                    if isWaiting {
                        Button("Cancel") { dismiss() }
                            .formButtonStyle()
                            .keyboardShortcut(.cancelAction)
                    } else {
                        Button("Done") { dismiss() }
                            .mainButtonStyle()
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
