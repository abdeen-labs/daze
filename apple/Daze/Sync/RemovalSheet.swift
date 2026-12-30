import DazeFFI
import SwiftUI

/// Removes devices, or with none replaces the account's keys, after showing exactly what
/// that does.
struct RemovalSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var model: RemovalModel

    let sync: SyncModel

    init(model: RemovalModel, sync: SyncModel) {
        self.model = model
        self.sync = sync
    }

    var body: some View {
        SyncSheetFrame(title: title) {
            switch model.phase {
            case .planning:
                RemovalProgress(text: "Working out what this changes…")
                CancelButton { dismiss() }
            case .reviewing:
                if let view = model.view {
                    #if os(macOS)
                        ScrollView {
                            RemovalReview(model: model, view: view, sync: sync)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .scrollBounceBehavior(.basedOnSize)
                        .frame(maxHeight: 460)
                        .fixedSize(horizontal: false, vertical: true)
                    #else
                        RemovalReview(model: model, view: view, sync: sync)
                    #endif
                    SyncSheetButtons(
                        confirm: confirmLabel(view), canConfirm: model.canGoOn,
                        cancel: { dismiss() }
                    ) { Task { await model.goOn() } }
                }
            case .writingKey:
                if let key = model.recoveryKey {
                    RecoveryKeyView(model: key)
                    KeyStepActions(
                        key: key, first: "Continue", last: "Finish", cancel: { dismiss() },
                        begin: {}
                    ) { written in Task { await model.finish(with: written) } }
                }
            case .removing:
                RemovalProgress(text: "Replacing the account’s keys. This can take a moment…")
            case .done:
                Label(doneMessage, systemImage: "checkmark.circle")
                    .fixedSize(horizontal: false, vertical: true)
                DoneButton { dismiss() }
            case .goesOnLater:
                Text(
                    "The sync server can’t be reached or is busy. Daze finishes this by itself, as you agreed to it."
                )
                .fixedSize(horizontal: false, vertical: true)
                UnsettledKeyNote(model: model)
                DoneButton { dismiss() }
            case .keyNotInstalled(let message):
                Text("The removal is done, but your new recovery key isn’t in force yet.")
                    .fontWeight(.medium)
                    .fixedSize(horizontal: false, vertical: true)
                SettingsWarning(message: Text(message))
                UnsettledKeyNote(model: model)
                SyncSheetButtons(confirm: "Try Again", cancel: { dismiss() }) {
                    Task { await model.installWrittenKey() }
                }
            case .failed(let message):
                SettingsWarning(message: Text(message))
                UnsettledKeyNote(model: model)
                SyncSheetButtons(confirm: "Try Again", cancel: { dismiss() }) {
                    Task { await model.plan() }
                }
            }
        }
        .task { await model.plan() }
        .interactiveDismissDisabled(model.phase == .removing || model.phase == .writingKey)
    }

    private var title: LocalizedStringKey {
        if model.phase == .writingKey { return "Your New Recovery Key" }
        if model.view?.isRepair == true { return "Repair the Device List" }
        return switch model.requested.count {
        case 0: "Replace the Account’s Keys"
        case 1: "Remove a Device"
        default: "Remove Devices"
        }
    }

    private func confirmLabel(_ view: RemovalView) -> LocalizedStringKey {
        if model.needsNewKey, !model.hasWrittenKey { return "Continue" }
        if view.isRepair { return "Repair" }
        return model.requested.isEmpty ? "Replace Keys" : "Remove"
    }

    private var doneMessage: LocalizedStringKey {
        model.installedNewKey
            ? "Done. The account has new keys. Your new recovery key works now, and the former one doesn’t."
            : "Done. The account has new keys, and only the devices you kept have them."
    }
}

private struct UnsettledKeyNote: View {
    let model: RemovalModel

    var body: some View {
        if model.hasUnsettledKey {
            Text(
                model.phase == .goesOnLater && !model.submittedNewKey
                    ? "Keep both your former recovery key and the new one: it isn’t certain which works. Once this is finished, choose Replace on the Sync page to get one that does."
                    : "Keep both your former recovery key and the new one until this is finished. Only then is it certain that the new one works."
            )
            .fontWeight(.medium)
            .fixedSize(horizontal: false, vertical: true)
        }
    }
}

private struct RemovalProgress: View {
    let text: LocalizedStringKey

    var body: some View {
        HStack(spacing: Theme.Space.m) {
            ProgressView().controlSize(.small)
            Text(text).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, minHeight: 80)
    }
}

private struct CancelButton: View {
    let action: () -> Void

    var body: some View {
        HStack {
            Spacer()
            Button("Cancel", role: .cancel, action: action)
                .formButtonStyle()
                .keyboardShortcut(.cancelAction)
        }
    }
}

// MARK: - The plan

private struct RemovalReview: View {
    @Bindable var model: RemovalModel
    let view: RemovalView
    let sync: SyncModel

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xl) {
            if model.changedMeanwhile {
                SettingsWarning(
                    message: Text(
                        "Something in the account changed meanwhile, so this isn’t finished. Look at it again."
                    ))
                UnsettledKeyNote(model: model)
            }
            if view.isRepair {
                Text(
                    "The server’s list of your devices can’t be trusted. This writes a new one from the last list \(DeviceWording.thisDevice) trusts. Devices you added recently may be missing from it and have to be paired again."
                )
                .fixedSize(horizontal: false, vertical: true)
            }
            if !leaving.isEmpty {
                PlanSection(title: "These lose access") {
                    ForEach(leaving, id: \.id) { row($0) }
                }
            }
            if !view.inDoubt.isEmpty {
                PlanSection(
                    title: leaving.isEmpty ? "These lose access" : "These lose access too",
                    note:
                        "A device that was itself removed had added them. If one is yours, pair it again afterward."
                ) {
                    ForEach(view.inDoubt, id: \.id) { row($0) }
                }
            }
            if !view.unlisted.isEmpty {
                PlanSection(
                    title: "Locked out: devices only the server lists",
                    note: view.isRepair
                        ? "One of them may be yours, if you added it recently. Pair it again afterward."
                        : "None of your devices approved them."
                ) {
                    ForEach(view.unlisted, id: \.id) { UnlistedDeviceLabel(device: $0) }
                }
            }
            PlanSection(title: "These stay and get the new keys") {
                ForEach(view.remaining, id: \.id) { device in
                    if model.canAlsoRemove(device.id) {
                        TextWithActions {
                            row(device)
                        } actions: {
                            Button("Not Mine") { Task { await model.alsoRemove(device.id) } }
                                .formButtonStyle(small: true)
                                .help("Remove this device too")
                        }
                    } else {
                        row(device)
                    }
                }
            }
            if !model.others.isEmpty {
                Toggle("I know every device that stays", isOn: $model.knowsAll)
            }
            WronglyRemovedSections(view: view)
            RecoveryAdviceSection(model: model, recovery: view.recovery, sync: sync)
        }
    }

    /// Without the ones that have a section of their own.
    private var leaving: [ListedDeviceView] {
        view.leaving.filter { device in !view.inDoubt.contains { $0.id == device.id } }
    }

    private func row(_ device: ListedDeviceView) -> some View {
        let known = sync.devices?.devices.first { $0.id == device.id }
        return DeviceLabel(device, kind: known?.kind, isThisDevice: device.id == sync.thisDeviceID)
    }
}

private struct WronglyRemovedSections: View {
    let view: RemovalView

    var body: some View {
        if !view.wronglyRemoved.isEmpty {
            PlanSection(
                title: "Removed earlier, perhaps wrongly",
                note:
                    "A device that is leaving had removed them. If one is yours, pair it again afterward."
            ) {
                ForEach(view.wronglyRemoved, id: \.id) { DeviceLabel($0) }
            }
        }
        if !view.perhapsWronglyRemoved.isEmpty {
            PlanSection(
                title: "Are these yours?",
                note:
                    "They were removed at some time by a device that’s no longer in the account. There needn’t be anything wrong. If you still use one, pair it again afterward."
            ) {
                ForEach(view.perhapsWronglyRemoved, id: \.id) { DeviceLabel($0) }
            }
        }
    }
}

/// Only what the engine says about the recovery key. An ordinary removal has nothing here.
private struct RecoveryAdviceSection: View {
    @Bindable var model: RemovalModel
    let recovery: RecoveryAdviceView
    let sync: SyncModel

    var body: some View {
        switch recovery {
        case .keep:
            EmptyView()
        case .askAboutChange(let by, let atMs):
            PlanSection(title: "Was that you?") {
                Text(
                    "\(RecoveryKeyWording.change(by, atMs, on: sync.thisDeviceID)) If that wasn’t you, someone else has a key to your account."
                )
                .fixedSize(horizontal: false, vertical: true)
                Toggle("Yes, I replaced the recovery key", isOn: $model.ownsChange)
                if let suspect = model.suspect {
                    Button("That Wasn’t Me. Remove That Device Too") {
                        Task { await model.alsoRemove(suspect.id) }
                    }
                    .formButtonStyle()
                }
            }
        case .mustReplace(let by, let atMs):
            PlanSection(title: "You need a new recovery key") {
                Text(
                    "\(RecoveryKeyWording.change(by, atMs, on: sync.thisDeviceID)) That device is out or on its way out, so someone else may know the key you have now. You’ll write down a new one next."
                )
                .fixedSize(horizontal: false, vertical: true)
            }
        case .mustReplaceAnyway:
            PlanSection(title: "You need a new recovery key") {
                Text(
                    model.view?.isRepair == true
                        ? "A repair always needs one. You’ll write it down next."
                        : model.requested.isEmpty
                            ? "New keys for the account include a new recovery key. You’ll write it down next."
                            : "A device that you never confirmed as yours has used the one you have now. You’ll write down a new one next."
                )
                .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

private struct PlanSection<Content: View>: View {
    let title: LocalizedStringKey
    var note: LocalizedStringKey?
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.m) {
            VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                Text(title).fontWeight(.semibold).accessibilityAddTraits(.isHeader)
                if let note {
                    Text(note)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            VStack(alignment: .leading, spacing: rowSpacing) { content }
        }
    }

    /// On iPhone a row's button is below it, and has to stay closer to it than to the next.
    private var rowSpacing: CGFloat {
        #if os(macOS)
            Theme.Space.m
        #else
            Theme.Space.xxl
        #endif
    }
}
