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
            .fadesScrollEdges()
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

/// Creates a sync account after naming this device and presenting a new recovery key.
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
            } finish: {
                create(with: $0)
            }
        }
        .disabled(isWorking)
        .interactiveDismissDisabled(isWorking || isAtKey)
    }

    private func create(with recoveryKey: RecoveryKey) {
        isWorking = true
        failure = nil
        Task {
            do {
                // If offline, the Sync settings view shows that setup will finish automatically.
                _ = try await sync.createAccount(
                    name: name, inviteCode: inviteCode, recoveryKey: recoveryKey)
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

/// Action buttons for multi-step sheets that include a recovery key step.
struct KeyStepActions: View {
    /// Nil before the recovery key step.
    let key: RecoveryKeyModel?
    let first: LocalizedStringKey
    /// Confirm button label on the recovery key step.
    let last: LocalizedStringKey
    var isWorking = false
    var canBegin = true
    let cancel: () -> Void
    let begin: () -> Void
    /// Called with the generated recovery key when the user proceeds.
    let finish: (RecoveryKey) -> Void

    var body: some View {
        switch key?.phase {
        case nil:
            SyncSheetButtons(
                confirm: first, isWorking: isWorking, canConfirm: canBegin, cancel: cancel,
                action: begin)
        case .loading:
            SyncSheetButtons(confirm: last, canConfirm: false, cancel: cancel) {}
        case .showing:
            SyncSheetButtons(confirm: last, isWorking: isWorking, cancel: cancel) {
                if let key = key?.key { finish(key) }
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

/// Replaces the recovery key or completes a device removal that requires a new recovery key.
struct NewRecoveryKeySheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var model: KeyReplacement
    @State private var isAtKey: Bool

    /// Pass the device whose removal requires a new key, or nil for a standalone key replacement.
    init(removing device: DeviceView? = nil, sync: SyncModel) {
        model = KeyReplacement(removing: device, sync: sync)
        isAtKey = device != nil
    }

    var body: some View {
        SyncSheetFrame(title: model.device == nil ? "Replace recovery key" : "New recovery key") {
            if model.isDone {
                Text("Your new recovery key is active and the old key no longer works.")
                    .fixedSize(horizontal: false, vertical: true)
                DoneButton { dismiss() }
            } else {
                if !isAtKey {
                    Text(
                        "Generates a new recovery key. The old key stops working once replaced."
                    )
                    .fixedSize(horizontal: false, vertical: true)
                } else {
                    if let device = model.device {
                        Text(
                            "Removing “\(DeviceWording.name(device.name))” requires a new recovery key."
                        )
                        .fixedSize(horizontal: false, vertical: true)
                    }
                    RecoveryKeyView(model: model.key).task { await model.key.load() }
                }
                if let failure = model.failure {
                    SettingsWarning(message: Text(failure))
                    Text("Keep both your old and new recovery keys until replacement succeeds.")
                        .fixedSize(horizontal: false, vertical: true)
                }
                KeyStepActions(
                    key: isAtKey ? model.key : nil, first: "Continue", last: last,
                    isWorking: model.isWorking, cancel: { dismiss() }, begin: { isAtKey = true }
                ) { key in Task { await model.finish(with: key) } }
            }
        }
        .disabled(model.isWorking)
        .interactiveDismissDisabled(isAtKey && !model.isDone)
    }

    private var last: LocalizedStringKey {
        if model.failure != nil { return "Try again" }
        return model.device == nil ? "Replace key" : "Remove device"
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
