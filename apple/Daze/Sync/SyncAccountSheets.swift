import DazeFFI
import SwiftUI

/// Shared sheet container for Sync settings.
struct SyncSheetFrame<Content: View>: View {
    let title: LocalizedStringKey
    @ViewBuilder let content: Content

    var body: some View {
        #if os(macOS)
            VStack(alignment: .leading, spacing: Theme.Space.xl) {
                Text(title)
                    .font(Theme.Typeface.page)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                content
            }
            .padding(Theme.Space.xxl)
            .frame(width: 520)
            .toggleStyle(.dazeCheck)
        #else
            ScrollView {
                VStack(alignment: .leading, spacing: Theme.Space.xl) {
                    Text(title)
                        .font(Theme.Typeface.phoneTitle)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    content
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, Theme.Phone.margin)
                .padding(.top, 32)
                .padding(.bottom, Theme.Space.xxl)
            }
            .scrollBounceBehavior(.basedOnSize)
            .scrollDismissesKeyboard(.interactively)
            .toggleStyle(.dazeSwitch)
        #endif
    }
}

/// Footer actions for Sync sheets: horizontal on macOS, stacked vertically on iPhone.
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
            VStack(spacing: Theme.Space.s) {
                Button(role: role, action: action) {
                    if isWorking { ProgressView() } else { Text(confirm) }
                }
                .buttonStyle(DazeButtonStyle(kind: .primary, fillsWidth: true))
                .disabled(!canConfirm || isWorking)
                Button("Cancel", role: .cancel, action: cancel)
                    .buttonStyle(DazeButtonStyle(kind: .quiet, fillsWidth: true))
                    .disabled(isWorking)
            }
        #endif
    }
}

/// Editable name for this device as shown on other synced devices.
struct DeviceNameField: View {
    @Binding var name: String

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xs) {
            Text("Device name")
            TextField("", text: $name).fieldSurface("Device name")
            Text("Shown on your other devices. Encrypted before syncing.")
                .font(Theme.Typeface.note)
                .foregroundStyle(.dazeMuted)
        }
    }
}

extension String {
    fileprivate var isBlank: Bool { allSatisfy(\.isWhitespace) }
}

// MARK: - Creating

/// Creates a sync account after naming this device and confirming a new recovery key.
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
        SyncSheetFrame(title: isAtKey ? "Recovery key" : "Create account") {
            if isAtKey {
                RecoveryKeyView(model: key).task { await key.load() }
            } else {
                DeviceNameField(name: $name)
                VStack(alignment: .leading, spacing: Theme.Space.xs) {
                    Text("Invite code")
                    TextField("", text: $inviteCode)
                        .codeEntry()
                        .fieldSurface("Invite code")
                    Text("Optional.")
                        .font(Theme.Typeface.note)
                        .foregroundStyle(.dazeMuted)
                }
            }
            if let failure { SettingsWarning(message: Text(failure)) }
            KeyStepActions(
                key: isAtKey ? key : nil, first: "Continue", last: "Create account",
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
                // If offline, the Sync settings view shows that setup will finish automatically.
                _ = try await sync.createAccount(
                    name: name, inviteCode: inviteCode, recoveryKey: written)
                dismiss()
            } catch {
                failure = UserNotice(error, during: .createAccount).message
                // Return to the first step so the user can fix the name or invite code while
                // keeping the same key.
                isAtKey = false
            }
            isWorking = false
        }
    }
}

/// Action buttons for multi-step sheets that include recovery key confirmation.
struct KeyStepActions: View {
    /// Nil before the recovery key step.
    let key: RecoveryKeyModel?
    let first: LocalizedStringKey
    /// Action label after the key is confirmed.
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
            SyncSheetButtons(confirm: "I saved it", canConfirm: false, cancel: cancel) {}
        case .showing:
            SyncSheetButtons(confirm: "I saved it", cancel: cancel) { key?.hide() }
        case .asking:
            SyncSheetButtons(
                confirm: last, isWorking: isWorking, canConfirm: key?.canConfirm == true,
                cancel: cancel
            ) {
                if let written = key?.confirm() { confirmed(written) }
            }
        case .failed:
            SyncSheetButtons(confirm: "Try again", cancel: cancel) { Task { await key?.load() } }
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
        SyncSheetFrame(title: "Recover account") {
            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                Text("Recovery key")
                TextField("", text: $key, axis: .vertical)
                    .font(Theme.Typeface.code)
                    .codeEntry()
                    .focused($isTyping)
                    .fieldSurface("Recovery key")
                    .privacySensitive()
                Text("Nine groups of four characters, not case-sensitive.")
                    .font(Theme.Typeface.note)
                    .foregroundStyle(.dazeMuted)
            }
            DeviceNameField(name: $name)
            Text("Remove any lost devices after signing in.")
                .foregroundStyle(.dazeMuted)
                .fixedSize(horizontal: false, vertical: true)
            if let failure { SettingsWarning(message: Text(failure)) }
            SyncSheetButtons(
                confirm: "Recover account", isWorking: isWorking,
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
        SyncSheetFrame(title: "Replace recovery key") {
            if isDone {
                Text(
                    "Your new recovery key is active and the old key no longer works. Discard the old recovery key."
                )
                .fixedSize(horizontal: false, vertical: true)
                DoneButton { dismiss() }
            } else {
                if let failure {
                    SettingsWarning(message: Text(failure))
                    Text("Keep both your old and new recovery keys until replacement succeeds.")
                        .fixedSize(horizontal: false, vertical: true)
                } else if isAtKey {
                    RecoveryKeyView(model: key).task { await key.load() }
                } else {
                    Text(
                        "Generates a new recovery key. The old key stops working as soon as you confirm the new one."
                    )
                    .fixedSize(horizontal: false, vertical: true)
                }
                KeyStepActions(
                    key: isAtKey ? key : nil, first: failure == nil ? "Continue" : "Try again",
                    last: "Replace key", isWorking: isWorking, cancel: { dismiss() }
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
                .buttonStyle(.dazePrimary)
                .keyboardShortcut(.defaultAction)
        }
    }
}

// MARK: - Leaving

/// Destructive confirmation sheet with inline error reporting.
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
            title: "Leave account", confirm: "Leave account",
            activity: .leaveAccount, action: sync.leaveAccount
        ) {
            Text(
                "\(DeviceWording.thisDeviceFirst) will stop syncing. Local calendars, rules, and settings remain on this device."
            )
            switch LeavingAdvice(sync.devices) {
            case .othersFinish:
                Text(
                    "To complete removal and rotate keys, open Daze on another synced device and remove \(DeviceWording.thisDevice)."
                )
            case .lastOne:
                Text(
                    "This is the last device on your account. You’ll need your recovery key to sign back in."
                )
                .fontWeight(.bold)
            case .unknown:
                Text(
                    "Open Daze on another synced device to remove \(DeviceWording.thisDevice) and rotate keys. If this is your last device, you’ll need your recovery key to sign back in."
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
            title: "Delete account", confirm: "Delete account", activity: .deleteAccount,
            canConfirm: isSure, action: sync.deleteAccount
        ) {
            Text(
                "Deletes all synced data from the server and stops syncing on all devices. Alerts will no longer be sent to your iPhone. Local calendars, rules, and settings stay on each device."
            )
            Text("This cannot be undone, even with your recovery key.")
                .fontWeight(.bold)
            Toggle("Delete account for all devices", isOn: $isSure)
        }
    }
}

struct ForgetAccountSheet: View {
    let sync: SyncModel

    var body: some View {
        ConfirmationSheet(
            title: "Forget account", confirm: "Forget account",
            activity: .forgetAccount, action: sync.forgetAccount
        ) {
            Text(
                "Removes account keys from \(DeviceWording.thisDevice). Local calendars, rules, and settings stay on this device, and other devices aren’t affected."
            )
            Text("To sync again, pair with another device or sign in with your recovery key.")
        }
    }
}

/// Confirms removing an unapproved device reported only by the server.
struct RemoveUnlistedSheet: View {
    let device: UnlistedDeviceView
    let sync: SyncModel
    /// Continues into key rotation after removal.
    let replaceKeys: () -> Void

    var body: some View {
        ConfirmationSheet(
            title: device.kind == .mac
                ? "Remove unapproved Mac" : "Remove unapproved iPhone",
            confirm: "Remove", activity: .removeDevice,
            action: { try await sync.removeUnlistedDevice(device.id) }, finished: replaceKeys
        ) {
            if sync.devices?.isAlarming == true {
                Text(
                    "This may be a device you recently added. Verify whether it still syncs before removing it; you can pair it again afterward."
                )
                .fontWeight(.bold)
            }
            Text("Immediately revokes server access. You’ll replace your account keys next.")
        }
    }
}

/// Guidance shown when leaving an account.
nonisolated enum LeavingAdvice: Equatable, Sendable {
    /// Another active device must remove this device to rotate keys.
    case othersFinish
    /// No other active devices remain; recovery key is required to return.
    case lastOne
    case unknown

    init(_ list: DeviceListView?) {
        guard let list else {
            self = .unknown
            return
        }
        // A signed-out device can't complete removal.
        self = list.devices.contains { !$0.isThisDevice && !$0.hasLeft } ? .othersFinish : .lastOne
    }
}
