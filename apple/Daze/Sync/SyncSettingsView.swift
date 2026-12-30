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
        SyncIntroduction(
            title: "Sync Unavailable",
            message: "This build has no sync server configured."
        )
        .syncPageLayout()
    }
}

extension View {
    /// Centers onboarding content on macOS and makes it scrollable on iOS.
    @ViewBuilder fileprivate func syncPageLayout() -> some View {
        #if os(macOS)
            frame(maxWidth: .infinity, maxHeight: .infinity)
        #else
            ScrollView {
                padding(Theme.Space.xxl).frame(maxWidth: .infinity)
            }
            .scrollBounceBehavior(.basedOnSize)
        #endif
    }
}

private struct SyncIntroduction: View {
    let title: LocalizedStringKey
    let message: LocalizedStringKey

    var body: some View {
        VStack(spacing: Theme.Space.l) {
            Image(systemName: "laptopcomputer.and.iphone")
                .font(.system(size: 40, weight: .light))
                .foregroundStyle(.dazeAccentInk)
                .accessibilityHidden(true)
            Text(title)
                .font(Theme.Typeface.period)
                .multilineTextAlignment(.center)
                .accessibilityAddTraits(.isHeader)
            Text(message)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: 440)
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
        VStack(spacing: Theme.Space.xxl) {
            SyncIntroduction(
                title: "Sync",
                message:
                    "End-to-end encrypted sync for rules, settings, local calendars, and iPhone alerts."
            )
            VStack(spacing: Theme.Space.l) {
                StartRow(
                    title: "Create account",
                    detail: "Start syncing on this device.", button: "Create…", isPrimary: true
                ) { show(.create) }
                Divider()
                StartRow(
                    title: "Join account", detail: Self.joining, button: "Join…"
                ) { show(.join) }
                Divider()
                StartRow(
                    title: "Use recovery key",
                    detail: "Recover access without another device.",
                    button: "Recover…"
                ) { show(.recover) }
            }
            .frame(maxWidth: 440)
            if trouble == .failed {
                SettingsWarning(
                    message: Text(
                        "Couldn’t set up the account. Check your invite code, if used, and try again."
                    )
                )
                .frame(maxWidth: 440, alignment: .leading)
            } else if let trouble {
                SyncStatusLine(progress: .trouble(trouble))
            }
        }
        .syncPageLayout()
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
                Text(title).fontWeight(.medium)
                Text(detail)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        } actions: {
            if isPrimary {
                Button(button, action: action).mainButtonStyle()
            } else {
                Button(button, action: action).formButtonStyle()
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
        .formStyle(.grouped)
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
                    Text(state.phase == .settingUp ? "Setting Up Sync" : "Sync")
                        .font(Theme.Typeface.detailTitle)
                        .accessibilityAddTraits(.isHeader)
                    if !state.isOut { SyncStatusLine(progress: SyncProgress(state)) }
                    if state.phase == .settingUp {
                        Text(
                            "Merging local data with your account. Sync continues in the background."
                        )
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    }
                }
            } actions: {
                if !state.isOut {
                    Button("Sync Now") { Task { await sync.syncNow() } }
                        .formButtonStyle()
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
                        ControlRow(spacing: Theme.Space.m) {
                            ForEach(remedies, id: \.self) { remedy in
                                if remedy == remedies.first {
                                    Button(remedy.label) { resolve(remedy) }.mainButtonStyle()
                                } else {
                                    Button(remedy.label) { resolve(remedy) }.formButtonStyle()
                                }
                            }
                        }
                        .rowButtons()
                        // Align buttons with the notice text above.
                        .padding(
                            .leading,
                            typeSize.isAccessibilitySize
                                ? 0 : Theme.Detail.iconColumn + Theme.Space.m)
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
    @Environment(\.dynamicTypeSize) private var typeSize

    let notice: SyncAttentionNotice

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.m) {
            // Hide the leading icon at accessibility text sizes to maximize width.
            if !typeSize.isAccessibilitySize {
                Image(systemName: "exclamationmark.circle")
                    .foregroundStyle(.dazeAccentInk)
                    .frame(width: Theme.Detail.iconColumn)
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                Text(notice.title).fontWeight(.semibold).accessibilityAddTraits(.isHeader)
                Text(notice.message)
                    .foregroundStyle(.secondary)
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
                        Button("Remove…", role: .destructive) { show(.unlisted(device)) }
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
                            Button("Rename…") {
                                name = device.name
                                isRenaming = true
                            }
                        } else {
                            Button("Remove…", role: .destructive) { show(.remove([device.id])) }
                        }
                    }
                }
            } else if sync.devicesFailure == nil {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity)
            }
            if let failure = sync.devicesFailure {
                TextWithActions {
                    Text(failure.message)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                } actions: {
                    Button("Try Again") { Task { await sync.loadDevices() } }
                        .formButtonStyle()
                }
            }
            #if os(macOS)
                Button("Add iPhone…", systemImage: "plus") { show(.addDevice) }
                    .buttonStyle(.plain)
                    .foregroundStyle(.dazeAccentInk)
            #else
                Button("Add Mac…") { show(.addDevice) }
            #endif
        } header: {
            Text("Devices")
        } footer: {
            #if os(macOS)
                Text(
                    "To add another Mac, open Settings > Sync on that Mac, click Join, and scan the code with a synced iPhone."
                )
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
            #else
                Text(
                    "To add another iPhone, open Settings > Sync on a synced Mac, click Add iPhone, and scan the code on the new iPhone."
                )
            #endif
        }
        .alert("Rename Device", isPresented: $isRenaming) {
            TextField("Name", text: $name)
            Button("Rename") {
                Task {
                    await commands.attempt(.renameDevice) { try await sync.renameThisDevice(name) }
                }
            }
            .disabled(name.allSatisfy(\.isWhitespace))
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Shown on your other synced devices. Doesn’t change the system device name.")
        }
    }
}

private struct DeviceRow<Label: View, Actions: View>: View {
    @ViewBuilder let label: Label
    @ViewBuilder let actions: Actions

    var body: some View {
        TextWithActions {
            label
        } actions: {
            actions.formButtonStyle(small: true)
        }
    }
}

private struct RecoveryKeySection: View {
    let show: (SyncSheet) -> Void

    var body: some View {
        Section("Recovery Key") {
            TextWithActions {
                Text(
                    "Required to recover your account if you lose all devices. Daze can’t show your current key, only replace it."
                )
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            } actions: {
                Button("Replace…") { show(.replaceKey) }
                    .formButtonStyle()
            }
        }
    }
}

private struct LeavingSection: View {
    let show: (SyncSheet) -> Void

    var body: some View {
        Section {
            ControlRow(spacing: Theme.Space.m) {
                Button("Leave Account…") { show(.leave) }
                    .formButtonStyle()
                Button("Delete Account…", role: .destructive) { show(.delete) }
                    .formButtonStyle()
            }
            .rowButtons()
        }
    }
}

#if os(macOS)
    // MARK: - In the main window

    /// Sidebar row for an active sync attention item; clicking opens Sync settings.
    struct SyncAttentionRow: View {
        @Environment(AppModel.self) private var model
        @Environment(\.openSettings) private var openSettings

        let attention: SyncAttention

        var body: some View {
            Button {
                model.settingsDestination = .sync
                openSettings()
            } label: {
                HStack(alignment: .firstTextBaseline, spacing: Theme.Space.s) {
                    Image(systemName: "exclamationmark.circle").foregroundStyle(.dazeAccentInk)
                    Text(SyncAttentionNotice(attention).title)
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                }
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .help("Open Sync settings")
        }
    }
#endif

#if DEBUG
    #Preview("Account") { SyncPreview(withSync: true) }
    #Preview("No Server") { SyncPreview(withSync: false) }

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
