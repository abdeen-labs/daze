import DazeFFI
import SwiftUI

/// Sync settings: account onboarding or active sync status and device management.
struct SyncSettingsView: View {
    @Environment(AppModel.self) private var model
    @State private var sheet: SyncSheet?

    let commands: SettingsCommands

    var body: some View {
        let sync = model.sync
        Group {
            switch sync.state.phase {
            case .off: NoSyncServerView()
            case .noAccount: StartSyncView(trouble: sync.state.trouble) { sheet = $0 }
            case .settingUp, .member:
                SyncAccountView(sync: sync, commands: commands) { sheet = $0 }
            }
        }
        .sheet(item: $sheet) { sheet in
            SyncSheetContent(sheet: sheet, sync: sync, commands: commands) { self.sheet = $0 }
                .id(sheet.id)
                .dazeSheet()
        }
        .onChange(of: sheet?.id) { sync.isAsking = sheet != nil }
        .onDisappear { sync.isAsking = false }
    }
}

/// Modal sheets presented from Sync settings.
enum SyncSheet: Identifiable {
    case create, recover
    /// Pair this device (`join`) or another device (`addDevice`).
    case join, addDevice
    case remove([String])
    case unlisted(UnlistedDeviceView)
    case keyChange(RecoveryKeyQuestion)
    case replaceKey, leave, delete, forget

    var id: String {
        switch self {
        case .create: "create"
        case .recover: "recover"
        case .join: "join"
        case .addDevice: "add-device"
        case .remove(let ids): "remove/" + ids.joined(separator: "/")
        case .unlisted(let device): "unlisted/\(device.id)"
        case .keyChange: "key-change"
        case .replaceKey: "replace-key"
        case .leave: "leave"
        case .delete: "delete"
        case .forget: "forget"
        }
    }
}

private struct SyncSheetContent: View {
    @Environment(AppModel.self) private var model

    let sheet: SyncSheet
    let sync: SyncModel
    let commands: SettingsCommands
    let show: (SyncSheet?) -> Void

    var body: some View {
        switch sheet {
        case .create: CreateAccountSheet(sync: sync)
        case .recover: RecoverAccountSheet(sync: sync)
        #if os(macOS)
            case .join: JoinAccountSheet(sync: sync)
            case .addDevice: AddPhoneSheet(sync: sync)
        #else
            case .join: JoinByScanningSheet(sync: sync, pushes: model.pushes)
            case .addDevice: AddMacSheet(sync: sync)
        #endif
        case .remove(let ids):
            RemovalSheet(model: RemovalModel(removing: ids, sync: sync), sync: sync)
        case .unlisted(let device):
            RemoveUnlistedSheet(device: device, sync: sync) { show(.remove([])) }
        case .keyChange(let question): KeyChangeSheet(question: question, sync: sync, show: show)
        case .replaceKey: ReplaceRecoveryKeySheet(sync: sync)
        case .leave: LeaveAccountSheet(sync: sync)
        case .delete: DeleteAccountSheet(sync: sync)
        case .forget: ForgetAccountSheet(sync: sync)
        }
    }
}

// MARK: - Without an account

private struct NoSyncServerView: View {
    var body: some View {
        EmptyPage(
            "Sync unavailable", icon: .devices,
            message: Text("This build has no sync server configured."))
    }
}

private struct StartSyncView: View {
    let trouble: SyncTrouble?
    let show: (SyncSheet) -> Void

    #if os(macOS)
        private static let joining: LocalizedStringKey =
            "Pair with an iPhone that already syncs."
    #else
        private static let joining: LocalizedStringKey =
            "Pair with a Mac that already syncs."
    #endif

    var body: some View {
        Form {
            Text(
                "End-to-end encrypted sync for rules, settings, local calendars, and iPhone alerts."
            )
            .foregroundStyle(.dazeMuted)
            .fixedSize(horizontal: false, vertical: true)
            StartRow(
                title: "Create account", detail: "Start syncing on this device.",
                button: "Create", isPrimary: true
            ) { show(.create) }
            StartRow(title: "Join account", detail: Self.joining, button: "Join") { show(.join) }
            StartRow(
                title: "Use recovery key", detail: "Recover access without another device.",
                button: "Recover"
            ) { show(.recover) }
            if trouble == .failed {
                SettingsWarning(
                    message: Text(
                        "Couldn’t set up the account. Check your invite code, if used, and try again."
                    ))
            } else if let trouble {
                SyncStatusLine(progress: .trouble(trouble))
            }
        }
        .formStyle(.daze)
    }
}

private struct StartRow: View {
    let title: LocalizedStringKey
    let detail: LocalizedStringKey
    let button: LocalizedStringKey
    var isPrimary = false
    let action: () -> Void

    var body: some View {
        TextWithActions {
            VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                Text(title).font(Theme.Typeface.strong)
                FormNote(detail)
            }
        } actions: {
            if isPrimary {
                Button(button, action: action).buttonStyle(.dazePrimary)
            } else {
                Button(button, action: action).buttonStyle(.dazeSecondary)
            }
        }
    }
}

// MARK: - In an account

private struct SyncAccountView: View {
    let sync: SyncModel
    let commands: SettingsCommands
    let show: (SyncSheet) -> Void

    /// Triggers a device list reload after each sync or change in attention state.
    private struct Moment: Equatable {
        let phase: SyncPhase
        let synced: Int64?
        let attention: [SyncAttention]
    }

    var body: some View {
        let state = sync.state
        Form {
            SyncStateSection(sync: sync)
            AttentionSections(sync: sync, commands: commands, show: show)
            #if os(iOS)
                PushPermissionSection(isOnSyncPage: true)
            #endif
            // Hide account management sections while the server rejects this device.
            if state.phase == .member, !state.isOut {
                DevicesSection(sync: sync, commands: commands, show: show)
                RecoveryKeySection(show: show)
                LeavingSection(show: show)
            }
        }
        .formStyle(.daze)
        .task(
            id: Moment(
                phase: state.phase, synced: state.lastSyncedMs, attention: state.attention)
        ) {
            if state.phase == .member, !state.isOut { await sync.loadDevices() }
        }
    }
}

private struct SyncStateSection: View {
    let sync: SyncModel

    var body: some View {
        let state = sync.state
        Section {
            TextWithActions {
                VStack(alignment: .leading, spacing: Theme.Space.xs) {
                    if state.phase == .settingUp {
                        Text("Setting up sync")
                            .font(Theme.Typeface.section)
                            .accessibilityAddTraits(.isHeader)
                    }
                    if !state.isOut { SyncStatusLine(progress: SyncProgress(state)) }
                    if state.phase == .settingUp {
                        Text(
                            "Merging local data with your account. Sync continues in the background."
                        )
                        .foregroundStyle(.dazeMuted)
                        .fixedSize(horizontal: false, vertical: true)
                    }
                }
            } actions: {
                if !state.isOut {
                    Button("Sync now") { Task { await sync.syncNow() } }
                        .buttonStyle(.dazeSecondary)
                        .disabled(state.isSyncing)
                }
            }
        }
    }
}

/// Renders one section per sync attention item, highest severity first.
private struct AttentionSections: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dynamicTypeSize) private var typeSize

    let sync: SyncModel
    let commands: SettingsCommands
    let show: (SyncSheet) -> Void

    var body: some View {
        let attention = sync.state.attention
        let stuck = sync.stuckRemoval
        ForEach(attention, id: \.self) { one in
            let notice = SyncAttentionNotice(
                one, duringAlarm: attention.contains(.deviceListAlarm),
                knowsRemoval: !stuck.isEmpty)
            let remedies = notice.remedies.filter {
                $0 != .confirmDevices || sync.canReviewDevices
            }
            Section {
                VStack(alignment: .leading, spacing: Theme.Space.m) {
                    AttentionText(notice: notice)
                    if !remedies.isEmpty {
                        WrappingLine(spacing: Theme.Space.m) {
                            ForEach(remedies, id: \.self) { remedy in
                                Button(remedy.label) { resolve(remedy) }
                                    .buttonStyle(
                                        DazeButtonStyle(
                                            kind: remedy == remedies.first ? .primary : .secondary,
                                            size: .small))
                            }
                        }
                        // Align buttons with the notice text above.
                        .padding(
                            .leading,
                            typeSize.isAccessibilitySize
                                ? 0 : AttentionText.iconColumn + Theme.Space.m)
                    }
                }
            }
        }
    }

    private func resolve(_ remedy: SyncRemedy) {
        switch remedy {
        case .repairList, .replaceKeys: show(.remove([]))
        case .removeLeftDevice:
            Task {
                if sync.devices == nil { await sync.loadDevices() }
                show(.remove((sync.devices?.devices ?? []).filter(\.hasLeft).map(\.id)))
            }
        case .planRemovalAgain: show(.remove(sync.stuckRemoval))
        case .abandonRemoval:
            Task { await commands.attempt(.abandonRemoval) { try await sync.abandonRemoval() } }
        case .forgetAccount: show(.forget)
        case .confirmDevices:
            Task {
                let review = await commands.attempt(.confirmDevices) {
                    try await sync.reviewDevices()
                }
                if case .askAboutKey(let question) = review { show(.keyChange(question)) }
            }
        case .showCalendars: model.settingsDestination = .calendars(id: nil)
        }
    }
}

private struct AttentionText: View {
    static let iconColumn: CGFloat = 20

    @Environment(\.dynamicTypeSize) private var typeSize

    let notice: SyncAttentionNotice

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.m) {
            // Hide the leading icon at accessibility text sizes to maximize width.
            if !typeSize.isAccessibilitySize {
                Icon(.alert)
                    .foregroundStyle(.dazeAccent)
                    .frame(width: AttentionText.iconColumn)
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                Text(notice.title).font(Theme.Typeface.strong).accessibilityAddTraits(.isHeader)
                Text(notice.message)
                    .foregroundStyle(.dazeMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

private struct DevicesSection: View {
    @State private var isRenaming = false
    @State private var name = ""

    let sync: SyncModel
    let commands: SettingsCommands
    let show: (SyncSheet) -> Void

    var body: some View {
        Section {
            if let list = sync.devices {
                ForEach(list.unlisted, id: \.id) { device in
                    DeviceRow {
                        UnlistedDeviceLabel(device: device)
                    } actions: {
                        Button("Remove", role: .destructive) { show(.unlisted(device)) }
                    }
                }
                ForEach(list.devices, id: \.id) { device in
                    DeviceRow {
                        DeviceLabel(
                            name: device.name, addedBy: device.addedBy, addedMs: device.addedMs,
                            kind: device.kind, isThisDevice: device.isThisDevice
                        ) {
                            if device.hasLeft {
                                DeviceBadge("Signed out")
                            } else if device.isNew {
                                DeviceBadge("New")
                            }
                        }
                    } actions: {
                        if device.isThisDevice {
                            Button("Rename") {
                                name = device.name
                                isRenaming = true
                            }
                        } else {
                            Button("Remove", role: .destructive) { show(.remove([device.id])) }
                        }
                    }
                }
            } else if sync.devicesFailure == nil {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity)
            }
            if let failure = sync.devicesFailure {
                TextWithActions {
                    Text(failure.message)
                        .foregroundStyle(.dazeMuted)
                        .fixedSize(horizontal: false, vertical: true)
                } actions: {
                    Button("Try again") { Task { await sync.loadDevices() } }
                        .buttonStyle(.dazeSecondary)
                }
            }
            #if os(macOS)
                Button("Add iPhone", icon: .plus) { show(.addDevice) }
                    .buttonStyle(.dazeSmall)
            #else
                Button("Add Mac", icon: .plus) { show(.addDevice) }
                    .buttonStyle(.dazeSmall)
            #endif
        } header: {
            Text("Devices")
        } footer: {
            #if os(macOS)
                Text(
                    "To add another Mac, open Settings > Sync on that Mac, click Join, and scan the code with a synced iPhone."
                )
            #else
                Text(
                    "To add another iPhone, open Settings > Sync on a synced Mac, click Add iPhone, and scan the code on the new iPhone."
                )
            #endif
        }
        .renameCard(
            "Rename device", isPresented: $isRenaming, name: $name,
            note: Text("Shown on your other synced devices. Doesn’t change the system device name.")
        ) {
            Task { await commands.attempt(.renameDevice) { try await sync.renameThisDevice(name) } }
        }
    }
}

private struct DeviceRow<Label: View, Actions: View>: View {
    @ViewBuilder let label: Label
    @ViewBuilder let actions: Actions

    var body: some View {
        WordsBetweenControls {
            label
        } leading: {
        } trailing: {
            actions.buttonStyle(.dazeSmall)
        }
    }
}

private struct RecoveryKeySection: View {
    let show: (SyncSheet) -> Void

    var body: some View {
        Section("Recovery key") {
            TextWithActions {
                Text(
                    "Required to recover your account if you lose all devices. Daze can’t show your current key, only replace it."
                )
                .foregroundStyle(.dazeMuted)
                .fixedSize(horizontal: false, vertical: true)
            } actions: {
                Button("Replace") { show(.replaceKey) }
                    .buttonStyle(.dazeSecondary)
            }
        }
    }
}

private struct LeavingSection: View {
    let show: (SyncSheet) -> Void

    var body: some View {
        Section {
            WrappingLine(spacing: Theme.Space.m) {
                Button("Leave account") { show(.leave) }
                    .buttonStyle(.dazeSecondary)
                Button("Delete account", role: .destructive) { show(.delete) }
                    .buttonStyle(.dazeSecondary)
            }
        }
    }
}

#if os(macOS)
    // MARK: - In the main window

    /// Agenda footer row for an active sync attention item; clicking opens Sync settings.
    struct SyncAttentionRow: View {
        @Environment(AppModel.self) private var model
        @Environment(\.openWindow) private var openWindow

        let attention: SyncAttention

        var body: some View {
            Button {
                model.settingsDestination = .sync
                openWindow(id: SettingsView.id)
            } label: {
                HStack(alignment: .firstTextBaseline, spacing: Theme.Space.s) {
                    Icon(.alert, size: 16).foregroundStyle(.dazeDanger)
                    Text(SyncAttentionNotice(attention).title)
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                }
                .font(Theme.Typeface.strong)
            }
            .buttonStyle(SideRowStyle(isOnTint: true))
            .help("Open Sync settings")
        }
    }
#endif

#if DEBUG
    #Preview("Account") { SyncPreview(withSync: true) }
    #Preview("No server") { SyncPreview(withSync: false) }

    private struct SyncPreview: View {
        @State private var model: AppModel

        init(withSync: Bool) {
            model = AppModel(
                engine: EngineClient { SampleEngine(withSync: withSync) },
                defaults: UserDefaults(suiteName: "dev.abdeen.calendar.preview") ?? .standard)
        }

        var body: some View {
            SyncSettingsView(commands: SettingsCommands(engine: model.engine))
                .environment(model)
                .frame(width: 700, height: 620)
                .task { await model.start() }
        }
    }
#endif
