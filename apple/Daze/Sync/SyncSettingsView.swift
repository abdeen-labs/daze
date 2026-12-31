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
            SyncSheetContent(sheet: sheet, sync: sync).dazeSheet()
        }
        .onChange(of: sheet) { sync.isAsking = sheet != nil }
        .onDisappear { sync.isAsking = false }
    }
}

/// Modal sheets presented from Sync settings.
enum SyncSheet: Hashable, Identifiable {
    case create, recover
    /// Pair this device (`join`) or another device (`addDevice`).
    case join, addDevice
    case replaceKey
    /// Presents a new recovery key required to complete removing this device.
    case remove(DeviceView)

    var id: Self { self }
}

private struct SyncSheetContent: View {
    @Environment(AppModel.self) private var model

    let sheet: SyncSheet
    let sync: SyncModel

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
        case .replaceKey: NewRecoveryKeySheet(sync: sync)
        case .remove(let device): NewRecoveryKeySheet(removing: device, sync: sync)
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
    @State private var question: Leaving?
    @State private var isLeaving = false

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
            if !state.isOut { SyncStateSection(sync: sync) }
            AttentionSections(sync: sync, commands: commands, show: show) { question = .signOut }
                .disabled(isLeaving)
            #if os(iOS)
                PushPermissionSection(isOnSyncPage: true)
            #endif
            // Hide account management sections while the server rejects this device.
            if state.phase == .member, !state.isOut {
                DevicesSection(sync: sync, commands: commands, show: show)
                RecoveryKeySection(show: show)
                LeavingSection(isLeaving: isLeaving) { question = $0 }
            }
        }
        .formStyle(.daze)
        .task(
            id: Moment(
                phase: state.phase, synced: state.lastSyncedMs, attention: state.attention)
        ) {
            if state.phase == .member, !state.isOut { await sync.loadDevices() }
        }
        .question({ Text($0.question) }, presenting: $question) { leaving in
            CommandButton(leaving.confirm, role: .destructive) { leave(leaving) }
            CommandButton("Cancel", role: .cancel) {}
        } message: { leaving in
            Text(leaving.message(isOut: state.isOut, isOnlyDevice: sync.isOnlyDevice))
        }
    }

    private func leave(_ leaving: Leaving) {
        isLeaving = true
        Task {
            await commands.attempt(leaving.activity) {
                switch leaving {
                case .signOut: try await sync.signOut()
                case .delete: try await sync.deleteAccount()
                }
            }
            isLeaving = false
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
                    SyncStatusLine(progress: SyncProgress(state))
                    if state.phase == .settingUp {
                        Text(
                            "Merging local data with your account. Sync continues in the background."
                        )
                        .foregroundStyle(.dazeMuted)
                        .fixedSize(horizontal: false, vertical: true)
                    }
                }
            } actions: {
                Button("Sync now") { Task { await sync.syncNow() } }
                    .buttonStyle(.dazeSecondary)
                    .disabled(state.isSyncing)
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
    let signOut: () -> Void

    var body: some View {
        ForEach(sync.state.attention, id: \.self) { attention in
            let notice = SyncAttentionNotice(attention, newDevices: sync.newDevices)
            Section {
                VStack(alignment: .leading, spacing: Theme.Space.m) {
                    AttentionText(notice: notice)
                    if let remedy = notice.remedy {
                        Button(remedy.label) { resolve(remedy) }
                            .buttonStyle(DazeButtonStyle(kind: .primary, size: .small))
                            // Align button with the notice text above.
                            .padding(
                                .leading,
                                typeSize.isAccessibilitySize
                                    ? 0 : SyncStatusLine.iconColumn + Theme.Space.m)
                    }
                }
            }
        }
    }

    private func resolve(_ remedy: SyncRemedy) {
        switch remedy {
        case .signOut: signOut()
        case .replaceRecoveryKey: show(.replaceKey)
        case .acknowledge(let ids):
            Task {
                await commands.attempt(.acknowledgeDevices) {
                    try await sync.acknowledgeDevices(ids)
                }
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
                Icon(.alert)
                    .foregroundStyle(.dazeAccent)
                    .frame(width: SyncStatusLine.iconColumn)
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
    @State private var pendingRemoval: DeviceView?
    /// ID of the device currently being removed.
    @State private var removing: String?

    #if os(macOS)
        private static let addTitle: LocalizedStringKey = "Add iPhone"
    #else
        private static let addTitle: LocalizedStringKey = "Add Mac"
    #endif

    let sync: SyncModel
    let commands: SettingsCommands
    let show: (SyncSheet) -> Void

    var body: some View {
        Section {
            if let devices = sync.devices {
                ForEach(devices, id: \.id) { device in
                    WordsBetweenControls {
                        DeviceLabel(device: device)
                    } leading: {
                    } trailing: {
                        Group {
                            if device.isThisDevice {
                                Button("Rename") {
                                    name = device.name
                                    isRenaming = true
                                }
                            } else if device.id == removing {
                                ProgressView().controlSize(.small)
                            } else {
                                Button("Remove", role: .destructive) { pendingRemoval = device }
                                    .disabled(removing != nil)
                            }
                        }
                        .buttonStyle(.dazeSmall)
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
            // Attach sheet/alert modifiers to a single row since Section applies modifiers to every row.
            Button(Self.addTitle, icon: .plus) { show(.addDevice) }
                .buttonStyle(.dazeSmall)
                .renameCard(
                    "Rename device", isPresented: $isRenaming, name: $name,
                    note: Text(
                        "Shown on your other synced devices. Doesn’t change the system device name.")
                ) {
                    Task {
                        await commands.attempt(.renameDevice) {
                            try await sync.renameThisDevice(name)
                        }
                    }
                }
                .question(
                    { Text(DeviceWording.removalQuestion($0.kind)) }, presenting: $pendingRemoval
                ) { device in
                    CommandButton("Remove", role: .destructive) { remove(device) }
                    CommandButton("Cancel", role: .cancel) {}
                } message: { device in
                    Text(
                        "“\(DeviceWording.name(device.name))” will stop syncing. Local data remains on that device."
                    )
                }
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
    }

    private func remove(_ device: DeviceView) {
        removing = device.id
        Task {
            let isRemoved = await commands.attempt(.removeDevice) {
                try await sync.removeDevice(device.id)
            }
            removing = nil
            if isRemoved == false { show(.remove(device)) }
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
    let isLeaving: Bool
    let ask: (Leaving) -> Void

    var body: some View {
        Section {
            WrappingLine(spacing: Theme.Space.m) {
                Button("Sign out") { ask(.signOut) }
                Button("Delete account", role: .destructive) { ask(.delete) }
                if isLeaving { ProgressView().controlSize(.small) }
            }
            .buttonStyle(.dazeSecondary)
            .disabled(isLeaving)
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
