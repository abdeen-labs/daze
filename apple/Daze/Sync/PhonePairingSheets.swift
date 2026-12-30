#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// Pairs this iPhone with an existing account by scanning a code from a Mac.
    struct JoinByScanningSheet: View {
        @Environment(\.dismiss) private var dismiss
        @State private var name: String
        @State private var reader: CodeReader
        @State private var pairing: PairingModel?

        let sync: SyncModel
        let pushes: PushedAlerts?

        init(sync: SyncModel, pushes: PushedAlerts?, camera: CameraAccess = .system) {
            self.sync = sync
            self.pushes = pushes
            name = sync.suggestedName
            reader = CodeReader(.joinAccount, camera: camera)
        }

        var body: some View {
            SyncSheetFrame(title: "Join account") {
                if let pairing {
                    ScannedPairing(
                        model: pairing, done: "iPhone added to your account.",
                        again: { self.pairing = nil })
                    if pairing.phase == .done {
                        // The engine marks existing devices as new until reviewed.
                        Text("Review your devices in Sync settings and confirm you recognize them.")
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if pairing.phase == .done, let pushes, pushes.permission == .notAsked {
                        Text("Allow notifications to receive alerts on this iPhone.")
                            .fixedSize(horizontal: false, vertical: true)
                        Button("Allow notifications") { Task { await pushes.askPermission() } }
                            .buttonStyle(.dazeWide)
                    }
                } else {
                    Text(
                        "On a Mac already synced with your account, open Daze > Settings > Sync and click Add iPhone."
                    )
                    .fixedSize(horizontal: false, vertical: true)
                    DeviceNameField(name: $name)
                    CodeReaderView(
                        reader: reader, canRead: !name.allSatisfy(\.isWhitespace), accept: join)
                    Text(
                        "If you only have another iPhone, sign in with your recovery key instead."
                    )
                    .font(Theme.Typeface.note)
                    .foregroundStyle(.dazeMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    PairingCancelButton { dismiss() }
                }
            }
            .interactiveDismissDisabled(pairing?.phase == .finishing)
        }

        private func join(with code: String) async throws {
            let attempt = try await sync.join(with: code, name: name)
            pairing = PairingModel(.joinAccount) { attempt }
        }
    }

    /// Pairs a Mac with this account by scanning its code and confirming approval.
    struct AddMacSheet: View {
        @Environment(\.dismiss) private var dismiss
        @State private var reader: CodeReader
        @State private var mac: ScannedMac?
        @State private var pairing: PairingModel?

        let sync: SyncModel

        init(sync: SyncModel, camera: CameraAccess = .system, scanned mac: ScannedMac? = nil) {
            self.sync = sync
            self.mac = mac
            reader = CodeReader(.addMac, camera: camera)
        }

        var body: some View {
            SyncSheetFrame(title: "Add Mac") {
                if let pairing {
                    ScannedPairing(model: pairing, done: "Mac added to your account.") {
                        mac = nil
                        self.pairing = nil
                    }
                } else if let mac {
                    // The Mac's name isn't available until after approval.
                    Text("Approve this Mac?")
                        .font(Theme.Typeface.page)
                        .accessibilityAddTraits(.isHeader)
                    Text(
                        "Only continue if this code is on your own Mac. It will receive all synced account data."
                    )
                    .fixedSize(horizontal: false, vertical: true)
                    SyncSheetButtons(confirm: "Add Mac", cancel: { dismiss() }) {
                        pairing = PairingModel(.addMac) { sync.approve(mac) }
                    }
                } else {
                    Text(
                        "On your Mac, open Daze > Settings > Sync, click Join, and scan the QR code."
                    )
                    .fixedSize(horizontal: false, vertical: true)
                    CodeReaderView(reader: reader) { mac = try await sync.scanMac($0) }
                    PairingCancelButton { dismiss() }
                }
            }
            .interactiveDismissDisabled(pairing?.phase == .finishing)
            .onDisappear { Task { await sync.loadDevices() } }
        }
    }

    /// Tracks a pairing attempt after scanning a code. Failures require generating a new code.
    private struct ScannedPairing: View {
        @Environment(\.dismiss) private var dismiss

        let model: PairingModel
        let done: LocalizedStringKey
        let again: () -> Void

        var body: some View {
            Group {
                switch model.phase {
                case .preparing, .showing, .finishing:
                    PairingFinishing(model: model).frame(minHeight: 160)
                    PairingCancelButton { dismiss() }
                case .done:
                    Label(done, icon: .done)
                    DoneButton { dismiss() }
                case .failed(let failure):
                    PairingFailure(failure: failure)
                    SyncSheetButtons(confirm: "Scan new code", cancel: { dismiss() }, action: again)
                }
            }
            .task { await model.run() }
        }
    }

    private struct PairingCancelButton: View {
        let action: () -> Void

        var body: some View {
            Button("Cancel", role: .cancel, action: action)
                .buttonStyle(DazeButtonStyle(kind: .quiet, fillsWidth: true))
        }
    }
#endif
