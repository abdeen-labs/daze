import DazeFFI
import SwiftUI

/// Removes devices, or rotates account keys when no devices are selected, after showing the impact.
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
                RemovalProgress(text: "Checking devices…")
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
                RemovalProgress(text: "Updating account keys…")
            case .done:
                Label(doneMessage, icon: .done)
                    .fixedSize(horizontal: false, vertical: true)
                DoneButton { dismiss() }
            case .goesOnLater:
                Text("The sync server is unavailable or busy. Completing removal automatically.")
                    .fixedSize(horizontal: false, vertical: true)
                UnsettledKeyNote(model: model)
                DoneButton { dismiss() }
            case .keyNotInstalled(let message):
                Text("Removal complete, but your new recovery key isn’t active yet.")
                    .fontWeight(.bold)
                    .fixedSize(horizontal: false, vertical: true)
                SettingsWarning(message: Text(message))
                UnsettledKeyNote(model: model)
                SyncSheetButtons(confirm: "Try again", cancel: { dismiss() }) {
                    Task { await model.installWrittenKey() }
                }
            case .failed(let message):
                SettingsWarning(message: Text(message))
                UnsettledKeyNote(model: model)
                SyncSheetButtons(confirm: "Try again", cancel: { dismiss() }) {
                    Task { await model.plan() }
                }
            }
        }
        .task { await model.plan() }
        .interactiveDismissDisabled(model.phase == .removing || model.phase == .writingKey)
    }

    private var title: LocalizedStringKey {
        if model.phase == .writingKey { return "New recovery key" }
        if model.view?.isRepair == true { return "Repair device list" }
        return switch model.requested.count {
        case 0: "Replace account keys"
        case 1: "Remove device"
        default: "Remove devices"
        }
    }

    private func confirmLabel(_ view: RemovalView) -> LocalizedStringKey {
        if model.needsNewKey, !model.hasWrittenKey { return "Continue" }
        if view.isRepair { return "Repair" }
        return model.requested.isEmpty ? "Replace keys" : "Remove"
    }

    private var doneMessage: LocalizedStringKey {
        model.installedNewKey
            ? "Account keys updated. Your new recovery key is active and the old key no longer works."
            : "Account keys updated for your remaining devices."
    }
}

private struct UnsettledKeyNote: View {
    let model: RemovalModel

    var body: some View {
        if model.hasUnsettledKey {
            Text(
                model.phase == .goesOnLater && !model.submittedNewKey
                    ? "Keep both your old and new recovery keys until this completes, then replace your recovery key in Sync settings."
                    : "Keep both your old and new recovery keys until this completes."
            )
            .fontWeight(.bold)
            .fixedSize(horizontal: false, vertical: true)
        }
    }
}

private struct RemovalProgress: View {
    let text: LocalizedStringKey

    var body: some View {
        HStack(spacing: Theme.Space.m) {
            ProgressView().controlSize(.small)
            Text(text).foregroundStyle(.dazeMuted)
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
                .buttonStyle(.dazeSecondary)
                .keyboardShortcut(.cancelAction)
        }
    }
}

// MARK: - Plan review

private struct RemovalReview: View {
    @Bindable var model: RemovalModel
    let view: RemovalView
    let sync: SyncModel

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xl) {
            if model.changedMeanwhile {
                SettingsWarning(
                    message: Text(
                        "Your account changed while reviewing. Confirm the updated list below."
                    ))
                UnsettledKeyNote(model: model)
            }
            if view.isRepair {
                Text(
                    "Rebuilds the device list from the last version \(DeviceWording.thisDevice) trusted. Recently added devices may need to be paired again."
                )
                .fixedSize(horizontal: false, vertical: true)
            }
            if !leaving.isEmpty {
                PlanSection(title: "Will lose access") {
                    ForEach(leaving, id: \.id) { row($0) }
                }
            }
            if !view.inDoubt.isEmpty {
                PlanSection(
                    title: "Will lose access",
                    note:
                        "Added by a removed device. If any belong to you, pair them again afterward."
                ) {
                    ForEach(view.inDoubt, id: \.id) { row($0) }
                }
            }
            if !view.unlisted.isEmpty {
                PlanSection(
                    title: "Unapproved devices",
                    note: view.isRepair
                        ? "Only reported by the server. Recently added devices may appear here and can be paired again afterward."
                        : "Not approved by any of your devices."
                ) {
                    ForEach(view.unlisted, id: \.id) { UnlistedDeviceLabel(device: $0) }
                }
            }
            PlanSection(title: "Remaining devices") {
                ForEach(view.remaining, id: \.id) { device in
                    if model.canAlsoRemove(device.id) {
                        TextWithActions {
                            row(device)
                        } actions: {
                            Button("Not mine") { Task { await model.alsoRemove(device.id) } }
                                .buttonStyle(.dazeSmall)
                                .help("Remove this device")
                        }
                    } else {
                        row(device)
                    }
                }
            }
            if !model.others.isEmpty {
                Toggle("I recognize every remaining device", isOn: $model.knowsAll)
            }
            WronglyRemovedSections(view: view)
            RecoveryAdviceSection(model: model, recovery: view.recovery, sync: sync)
        }
    }

    /// Devices being removed that aren't already listed under `inDoubt`.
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
                title: "Previously removed",
                note:
                    "Removed by a device now losing access. Pair any of yours again afterward."
            ) {
                ForEach(view.wronglyRemoved, id: \.id) { DeviceLabel($0) }
            }
        }
        if !view.perhapsWronglyRemoved.isEmpty {
            PlanSection(
                title: "Removed by past devices",
                note:
                    "Removed by a device no longer in your account. Pair any you still use again afterward."
            ) {
                ForEach(view.perhapsWronglyRemoved, id: \.id) { DeviceLabel($0) }
            }
        }
    }
}

/// Shows recovery key requirements from the engine plan, if any.
private struct RecoveryAdviceSection: View {
    @Bindable var model: RemovalModel
    let recovery: RecoveryAdviceView
    let sync: SyncModel

    var body: some View {
        switch recovery {
        case .keep:
            EmptyView()
        case .askAboutChange(let by, let atMs):
            PlanSection(title: "Recovery key replaced") {
                Text(
                    "\(RecoveryKeyWording.change(by, atMs, on: sync.thisDeviceID)) If you didn’t make this change, someone else may have access to your account."
                )
                .fixedSize(horizontal: false, vertical: true)
                Toggle("I replaced the recovery key", isOn: $model.ownsChange)
                if let suspect = model.suspect {
                    Button("Not me — remove device") {
                        Task { await model.alsoRemove(suspect.id) }
                    }
                    .buttonStyle(.dazeSecondary)
                }
            }
        case .mustReplace(let by, let atMs):
            PlanSection(title: "New recovery key required") {
                Text(
                    "\(RecoveryKeyWording.change(by, atMs, on: sync.thisDeviceID)) Because that device is being removed, you’ll create a new recovery key next."
                )
                .fixedSize(horizontal: false, vertical: true)
            }
        case .mustReplaceAnyway:
            PlanSection(title: "New recovery key required") {
                Text(
                    model.view?.isRepair == true
                        ? "Repairing the device list requires a new recovery key. You’ll create one next."
                        : model.requested.isEmpty
                            ? "Replacing account keys includes a new recovery key. You’ll create one next."
                            : "An unconfirmed device used your current recovery key. You’ll create a new recovery key next."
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
                Text(title).font(Theme.Typeface.section).accessibilityAddTraits(.isHeader)
                if let note {
                    Text(note)
                        .font(Theme.Typeface.note)
                        .foregroundStyle(.dazeMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            VStack(alignment: .leading, spacing: rowSpacing) { content }
        }
    }

    /// On iPhone, row actions sit below each row and need extra spacing between rows.
    private var rowSpacing: CGFloat {
        #if os(macOS)
            Theme.Space.m
        #else
            Theme.Space.xxl
        #endif
    }
}
