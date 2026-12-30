import DazeFFI
import SwiftUI

/// The Sync page: how the person's devices are kept in step, or how to begin.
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

/// Everything the page asks about in a sheet.
enum SyncSheet: Identifiable {
    case create, recover
    /// Let this device in, and let another one in: a Mac shows the code and an iPhone scans it.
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
            title: "Sync Isn’t Set Up",
            message:
                "This copy of Daze was built without a sync server, so your devices can’t be kept in step and no alerts are sent to your iPhone. Everything else works as usual."
        )
        .syncPageLayout()
    }
}

extension View {
    /// The page without an account: in the middle of the window, or on iPhone a page to scroll.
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
            "Let this Mac in with an iPhone that already syncs."
    #else
        private static let joining: LocalizedStringKey =
            "Let this iPhone in with a Mac that already syncs."
    #endif

    var body: some View {
        VStack(spacing: Theme.Space.xxl) {
            SyncIntroduction(
                title: "Keep Your Devices in Step",
                message:
                    "Daze syncs your rules, settings and local calendars, and sends alerts to your iPhone. Everything is encrypted on your devices, so the server can’t read it. There’s no name and no password."
            )
            VStack(spacing: Theme.Space.l) {
                StartRow(
                    title: "Create an account",
                    detail: "For your first device.", button: "Create…", isPrimary: true
                ) { show(.create) }
                Divider()
                StartRow(
                    title: "Join your account", detail: Self.joining, button: "Join…"
                ) { show(.join) }
                Divider()
                StartRow(
                    title: "Use your recovery key",
                    detail: "If you have none of your other devices at hand.",
                    button: "Recover…"
                ) { show(.recover) }
            }
            .frame(maxWidth: 440)
            if trouble == .failed {
                SettingsWarning(
                    message: Text(
                        "The account couldn’t be set up. Try again, and check the invite code if you used one."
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

    /// Reads the devices again after every sync and whenever something new needs the person.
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
            // Everything below would fail while the server doesn't let this device in.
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
                            "What’s on \(DeviceWording.thisDevice) is being combined with your account. You can leave this page; Daze goes on by itself."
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

/// One message for each thing that needs the person, the most serious first.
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
                        // In line with the text above.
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
            // The largest text needs the whole width.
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
                    "To add another Mac, open this page there, click Join, and scan its code with an iPhone that’s already in the account."
                )
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
            #else
                Text(
                    "To add another iPhone, open this page on a Mac that’s in the account, click Add iPhone, and scan its code with the new iPhone."
                )
            #endif
        }
        .alert("Rename This Device", isPresented: $isRenaming) {
            TextField("Name", text: $name)
            Button("Rename") {
                Task {
                    await commands.attempt(.renameDevice) { try await sync.renameThisDevice(name) }
                }
            }
            .disabled(name.allSatisfy(\.isWhitespace))
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(
                "Your other devices show this name. It doesn’t change what the device itself is called."
            )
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
                    "The key you wrote down is the only way back in if you lose every device. Daze can’t show it again, but it can give you a new one."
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

    /// A line in the sidebar while something about the account needs the person. A click goes
    /// to where it is dealt with.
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
            .help("Open the Sync settings")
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
