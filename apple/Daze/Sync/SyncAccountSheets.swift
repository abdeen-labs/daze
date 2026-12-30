import DazeFFI
import SwiftUI

/// The frame that the Sync page's sheets share.
struct SyncSheetFrame<Content: View>: View {
    let title: LocalizedStringKey
    @ViewBuilder let content: Content

    var body: some View {
        #if os(macOS)
            VStack(alignment: .leading, spacing: Theme.Space.xl) {
                Text(title)
                    .font(Theme.Typeface.detailTitle)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                content
            }
            .padding(Theme.Space.xxl)
            .frame(width: 520)
        #else
            NavigationStack {
                ScrollView {
                    VStack(alignment: .leading, spacing: Theme.Space.xl) { content }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(Theme.Space.xl)
                }
                .navigationTitle(title)
                .navigationBarTitleDisplayMode(.inline)
            }
        #endif
    }
}

/// The buttons at the end of a sheet: along the bottom on the Mac, and below each other on
/// iPhone, where what they agree to has to be read first.
struct SyncSheetButtons: View {
    let confirm: LocalizedStringKey
    var role: ButtonRole?
    var isWorking = false
    var canConfirm = true
    let cancel: () -> Void
    let action: () -> Void

    var body: some View {
        #if os(macOS)
            SheetActions(
                confirm: confirm, role: role, isWorking: isWorking, canConfirm: canConfirm,
                cancel: cancel, action: action)
        #else
            VStack(spacing: Theme.Space.l) {
                Button(role: role, action: action) {
                    Group {
                        if isWorking { ProgressView() } else { Text(confirm) }
                    }
                    .frame(maxWidth: .infinity)
                }
                .mainButtonStyle()
                .disabled(!canConfirm || isWorking)
                Button("Cancel", role: .cancel, action: cancel).disabled(isWorking)
            }
            .controlSize(.large)
        #endif
    }
}

/// The name that the person's other devices will show for this one.
struct DeviceNameField: View {
    @Binding var name: String

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xs) {
            Text("Name of \(DeviceWording.thisDevice)")
            TextField("", text: $name).sheetField("Name of \(DeviceWording.thisDevice)")
            Text("Your other devices show it. The server can’t read it.")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }
}

extension String {
    fileprivate var isBlank: Bool { allSatisfy(\.isWhitespace) }
}

// MARK: - Creating

/// Makes an account: a name for this device, then the recovery key, which has to be written
/// down before anything is created.
struct CreateAccountSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var name: String
    @State private var inviteCode = ""
    @State private var key: RecoveryKeyModel
    @State private var isAtKey = false
    @State private var isWorking = false
    @State private var failure: String?

    let sync: SyncModel

    init(sync: SyncModel) {
        self.sync = sync
        name = sync.suggestedName
        key = RecoveryKeyModel(sync: sync)
    }

    var body: some View {
        SyncSheetFrame(title: isAtKey ? "Your Recovery Key" : "Create an Account") {
            if isAtKey {
                RecoveryKeyView(model: key).task { await key.load() }
            } else {
                DeviceNameField(name: $name)
                VStack(alignment: .leading, spacing: Theme.Space.xs) {
                    Text("Invite code")
                    TextField("", text: $inviteCode)
                        .codeEntry()
                        .sheetField("Invite code")
                    Text("Leave it empty if you weren’t given one.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            if let failure { SettingsWarning(message: Text(failure)) }
            KeyStepActions(
                key: isAtKey ? key : nil, first: "Continue", last: "Create Account",
                isWorking: isWorking, canBegin: !name.isBlank, cancel: { dismiss() }
            ) {
                failure = nil
                isAtKey = true
            } confirmed: {
                create(with: $0)
            }
        }
        .disabled(isWorking)
        .interactiveDismissDisabled(isWorking || isAtKey)
    }

    private func create(with written: WrittenRecoveryKey) {
        isWorking = true
        failure = nil
        Task {
            do {
                // If the server can't be reached, the page behind shows that it goes on.
                _ = try await sync.createAccount(
                    name: name, inviteCode: inviteCode, recoveryKey: written)
                dismiss()
            } catch {
                failure = UserNotice(error, during: .createAccount).message
                // The name and the invite code are what can be corrected. The key on the
                // person's paper stays the one they'll use.
                isAtKey = false
            }
            isWorking = false
        }
    }
}

/// The buttons of a sheet that has a recovery key written down on the way.
struct KeyStepActions: View {
    /// Nil before that step.
    let key: RecoveryKeyModel?
    let first: LocalizedStringKey
    /// What happens once the key is confirmed.
    let last: LocalizedStringKey
    var isWorking = false
    var canBegin = true
    let cancel: () -> Void
    let begin: () -> Void
    let confirmed: (WrittenRecoveryKey) -> Void

    var body: some View {
        switch key?.phase {
        case nil:
            SyncSheetButtons(
                confirm: first, isWorking: isWorking, canConfirm: canBegin, cancel: cancel,
                action: begin)
        case .loading:
            SyncSheetButtons(confirm: "I Wrote It Down", canConfirm: false, cancel: cancel) {}
        case .showing:
            SyncSheetButtons(confirm: "I Wrote It Down", cancel: cancel) { key?.hide() }
        case .asking:
            SyncSheetButtons(
                confirm: last, isWorking: isWorking, canConfirm: key?.canConfirm == true,
                cancel: cancel
            ) {
                if let written = key?.confirm() { confirmed(written) }
            }
        case .failed:
            SyncSheetButtons(confirm: "Try Again", cancel: cancel) { Task { await key?.load() } }
        }
    }
}

// MARK: - Recovering

struct RecoverAccountSheet: View {
    @Environment(\.dismiss) private var dismiss
    @FocusState private var isTyping: Bool
    @State private var key = ""
    @State private var name: String
    @State private var isWorking = false
    @State private var failure: String?

    let sync: SyncModel

    init(sync: SyncModel) {
        self.sync = sync
        name = sync.suggestedName
    }

    var body: some View {
        SyncSheetFrame(title: "Use Your Recovery Key") {
            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                Text("Recovery key")
                TextField("", text: $key, axis: .vertical)
                    .font(.body.monospaced())
                    .codeEntry()
                    .focused($isTyping)
                    .sheetField("Recovery key")
                    .privacySensitive()
                Text(
                    "Nine groups of four letters and digits. It doesn’t matter whether you type capitals."
                )
                .font(.caption)
                .foregroundStyle(.secondary)
            }
            DeviceNameField(name: $name)
            Text("Once you’re in, look at the list of devices and remove those you lost.")
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            if let failure { SettingsWarning(message: Text(failure)) }
            SyncSheetButtons(
                confirm: "Recover Account", isWorking: isWorking,
                canConfirm: !key.isBlank && !name.isBlank, cancel: { dismiss() },
                action: recover)
        }
        .disabled(isWorking)
        .defaultFocus($isTyping, true)
        .interactiveDismissDisabled(isWorking)
    }

    private func recover() {
        isWorking = true
        failure = nil
        Task {
            do {
                try await sync.recoverAccount(recoveryKey: key, name: name)
                key = ""
                dismiss()
            } catch {
                failure = UserNotice(error, during: .recoverAccount).message
            }
            isWorking = false
        }
    }
}

// MARK: - Replacing the recovery key

struct ReplaceRecoveryKeySheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var key: RecoveryKeyModel
    @State private var isAtKey = false
    @State private var isWorking = false
    @State private var failure: String?
    @State private var isDone = false

    let sync: SyncModel

    init(sync: SyncModel) {
        self.sync = sync
        key = RecoveryKeyModel(sync: sync)
    }

    var body: some View {
        SyncSheetFrame(title: "Replace the Recovery Key") {
            if isDone {
                Text(
                    "The new recovery key works now, and the former one doesn’t. Destroy the paper with the former one."
                )
                .fixedSize(horizontal: false, vertical: true)
                DoneButton { dismiss() }
            } else {
                if let failure {
                    SettingsWarning(message: Text(failure))
                    Text(
                        "It isn’t certain which recovery key works now. Keep both until replacing it has worked."
                    )
                    .fixedSize(horizontal: false, vertical: true)
                } else if isAtKey {
                    RecoveryKeyView(model: key).task { await key.load() }
                } else {
                    Text(
                        "Daze makes a new key for you to write down. The former one stops working as soon as you’ve confirmed the new one."
                    )
                    .fixedSize(horizontal: false, vertical: true)
                }
                KeyStepActions(
                    key: isAtKey ? key : nil, first: failure == nil ? "Continue" : "Start Again",
                    last: "Replace Key", isWorking: isWorking, cancel: { dismiss() }
                ) {
                    failure = nil
                    isAtKey = true
                } confirmed: {
                    replace(with: $0)
                }
            }
        }
        .disabled(isWorking)
        .interactiveDismissDisabled(isWorking || isAtKey)
    }

    private func replace(with written: WrittenRecoveryKey) {
        isWorking = true
        Task {
            do {
                try await sync.replaceRecoveryKey(with: written)
                isDone = true
            } catch {
                failure = UserNotice(error, during: .replaceRecoveryKey).message
                key = RecoveryKeyModel(sync: sync)
                isAtKey = false
            }
            isWorking = false
        }
    }
}

struct DoneButton: View {
    let action: () -> Void

    var body: some View {
        HStack {
            Spacer()
            Button("Done", action: action)
                .mainButtonStyle()
                .keyboardShortcut(.defaultAction)
        }
    }
}

// MARK: - Leaving

/// Explains something that can't simply be undone, does it, and shows a failure in place.
private struct ConfirmationSheet<Content: View>: View {
    @Environment(\.dismiss) private var dismiss
    @State private var isWorking = false
    @State private var failure: String?

    let title: LocalizedStringKey
    let confirm: LocalizedStringKey
    let activity: EngineActivity
    var canConfirm = true
    let action: () async throws -> Void
    var finished: () -> Void = {}
    @ViewBuilder let content: Content

    var body: some View {
        SyncSheetFrame(title: title) {
            content.fixedSize(horizontal: false, vertical: true)
            if let failure { SettingsWarning(message: Text(failure)) }
            SyncSheetButtons(
                confirm: confirm, role: .destructive, isWorking: isWorking,
                canConfirm: canConfirm, cancel: { dismiss() }, action: run)
        }
        .interactiveDismissDisabled(isWorking)
    }

    private func run() {
        isWorking = true
        failure = nil
        Task {
            do {
                try await action()
                dismiss()
                finished()
            } catch {
                failure = UserNotice(error, during: activity).message
            }
            isWorking = false
        }
    }
}

struct LeaveAccountSheet: View {
    let sync: SyncModel

    var body: some View {
        ConfirmationSheet(
            title: "Leave the Account", confirm: "Leave Account",
            activity: .leaveAccount, action: sync.leaveAccount
        ) {
            Text(
                "\(DeviceWording.thisDeviceFirst) stops syncing. Your calendars, rules and settings stay on it."
            )
            switch LeavingAdvice(sync.devices) {
            case .othersFinish:
                Text(
                    "It still has the account’s keys until one of your other devices finishes the job: open Daze there and remove \(DeviceWording.thisDevice) when it asks you to."
                )
            case .lastOne:
                Text(
                    "This is the only device in the account. After this, only your recovery key leads back in. Make sure you have it."
                )
                .fontWeight(.medium)
            case .unknown:
                Text(
                    "If you have other devices in the account, one of them has to finish the job: open Daze there and remove \(DeviceWording.thisDevice) when it asks you to. If this is the only one, only your recovery key leads back in."
                )
            }
        }
    }
}

struct DeleteAccountSheet: View {
    @State private var isSure = false

    let sync: SyncModel

    var body: some View {
        ConfirmationSheet(
            title: "Delete the Account", confirm: "Delete Account", activity: .deleteAccount,
            canConfirm: isSure, action: sync.deleteAccount
        ) {
            Text(
                "This deletes everything on the server and ends syncing on all your devices. Alerts are no longer sent to your iPhone. Each device keeps the calendars, rules and settings it has."
            )
            Text("There is no way back, not even with the recovery key.")
                .fontWeight(.medium)
            Toggle("Delete the account for all my devices", isOn: $isSure)
        }
    }
}

struct ForgetAccountSheet: View {
    let sync: SyncModel

    var body: some View {
        ConfirmationSheet(
            title: "Forget the Account", confirm: "Forget Account",
            activity: .forgetAccount, action: sync.forgetAccount
        ) {
            Text(
                "\(DeviceWording.thisDeviceFirst) forgets the account’s keys. Your calendars, rules and settings stay on it, and your other devices aren’t affected."
            )
            Text(
                "To sync again, join the account with another device or your recovery key. If you have neither, there is no way back into it."
            )
        }
    }
}

/// A device that only the server lists.
struct RemoveUnlistedSheet: View {
    let device: UnlistedDeviceView
    let sync: SyncModel
    /// Goes on to replace the keys, which the device may have.
    let replaceKeys: () -> Void

    var body: some View {
        ConfirmationSheet(
            title: device.kind == .mac
                ? "Remove the Unapproved Mac" : "Remove the Unapproved iPhone",
            confirm: "Remove", activity: .removeDevice,
            action: { try await sync.removeUnlistedDevice(device.id) }, finished: replaceKeys
        ) {
            if sync.devices?.isAlarming == true {
                Text(
                    "It may be your own. The list \(DeviceWording.thisDevice) trusts can be missing devices you added recently. If you added one lately, check whether it still syncs before you remove this one. Yours can be paired again."
                )
                .fontWeight(.medium)
            }
            Text(
                "The server locks it out at once. It may already have the account’s keys, so Daze then has you replace them."
            )
        }
    }
}

/// What has to be said to someone who leaves.
nonisolated enum LeavingAdvice: Equatable, Sendable {
    /// Another device has to remove this one, which still has the keys.
    case othersFinish
    /// Only the recovery key leads back in.
    case lastOne
    case unknown

    init(_ list: DeviceListView?) {
        guard let list else {
            self = .unknown
            return
        }
        // One that signed out can't finish anything.
        self = list.devices.contains { !$0.isThisDevice && !$0.hasLeft } ? .othersFinish : .lastOne
    }
}
