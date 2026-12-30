#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// Lets this iPhone into the account of a Mac, whose code it scans.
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
            SyncSheetFrame(title: "Join Your Account") {
                if let pairing {
                    ScannedPairing(
                        model: pairing, done: "This iPhone is in your account.",
                        again: { self.pairing = nil })
                    if pairing.phase == .done {
                        // The engine takes every other device for new until then.
                        Text("Now look at the list of your devices, and say whether you know them all.")
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if pairing.phase == .done, let pushes, pushes.permission == .notAsked {
                        Text("Your alerts can come to this iPhone now, if you let Daze send notifications.")
                            .fixedSize(horizontal: false, vertical: true)
                        Button("Turn On Alerts") { Task { await pushes.askPermission() } }
                    }
                } else {
                    Text(
                        "You need a Mac that’s already in the account. Open Daze there, go to Settings > Sync, and click Add iPhone."
                    )
                    .fixedSize(horizontal: false, vertical: true)
                    DeviceNameField(name: $name)
                    CodeReaderView(
                        reader: reader, canRead: !name.allSatisfy(\.isWhitespace), accept: join)
                    Text(
                        "If you have only another iPhone, use your recovery key instead."
                    )
                    .font(.callout)
                    .foregroundStyle(.secondary)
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

    /// Lets a Mac into the account by scanning its code, after asking whether the person is
    /// adding it.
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
            SyncSheetFrame(title: "Add a Mac") {
                if let pairing {
                    ScannedPairing(model: pairing, done: "The Mac is in your account.") {
                        mac = nil
                        self.pairing = nil
                    }
                } else if let mac {
                    // The engine doesn't tell the Mac's name before it is in.
                    Text("Are You Adding This Mac?")
                        .font(Theme.Typeface.detailTitle)
                        .accessibilityAddTraits(.isHeader)
                    Text(
                        "Go on only if the code is on a Mac in front of you that belongs to you. It gets everything that’s in your account."
                    )
                    .fixedSize(horizontal: false, vertical: true)
                    SyncSheetButtons(confirm: "Add This Mac", cancel: { dismiss() }) {
                        pairing = PairingModel(.addMac) { sync.approve(mac) }
                    }
                } else {
                    Text(
                        "On the Mac, open Daze, go to Settings > Sync, and click Join. Then scan the code it shows."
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

    /// What comes after a code was accepted. A failure needs a new code from the other device.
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
                    Label(done, systemImage: "checkmark.circle")
                    DoneButton { dismiss() }
                case .failed(let failure):
                    PairingFailure(failure: failure)
                    SyncSheetButtons(confirm: "Scan a New Code", cancel: { dismiss() }, action: again)
                }
            }
            .task { await model.run() }
        }
    }

    private struct PairingCancelButton: View {
        let action: () -> Void

        var body: some View {
            Button("Cancel", role: .cancel, action: action)
                .controlSize(.large)
                .frame(maxWidth: .infinity)
        }
    }
#endif
