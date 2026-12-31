import DazeFFI
import Foundation
import Synchronization
import os

#if os(macOS)
    import AppKit
    import SystemConfiguration
#else
    import UIKit
#endif

/// Manages sync state, device lists, and all calls to the engine's sync API.
///
/// The engine is the source of truth: when it signals a change, state is reread. The engine
/// syncs automatically at launch, after local edits, and periodically; this model also triggers
/// syncs on app activation and network recovery.
///
/// Methods throw the engine's `SyncError`, formatted for display by `UserNotice`.
@Observable
final class SyncModel {
    private(set) var state = SyncState.off
    /// The account's devices as last loaded, or nil before loading or without an account.
    private(set) var devices: [DeviceView]?
    /// Error from the most recent device list load.
    private(set) var devicesFailure: UserNotice?

    /// True while a Sync settings sheet is presented, preventing external dismissal.
    @ObservationIgnored var isAsking = false

    /// Default display name for this device.
    let suggestedName: String
    /// Callback to withdraw notifications dismissed on other devices.
    @ObservationIgnored var onAlertsDismissed: ([String]) -> Void = { _ in }

    @ObservationIgnored private var engine: EngineClient?
    @ObservationIgnored private let relay = SyncRelay()
    @ObservationIgnored private var background: [Task<Void, Never>] = []
    @ObservationIgnored private var deviceReads = 0
    @ObservationIgnored private var newestDeviceRead = 0

    init(suggestedName: String = "") {
        self.suggestedName = suggestedName
    }

    isolated deinit {
        background.forEach { $0.cancel() }
    }

    // MARK: Listening

    /// Starts listening for engine sync updates. Call once after opening the engine.
    func start(engine: EngineClient) async {
        guard self.engine == nil else { return }
        self.engine = engine
        try? await engine.run { [relay] in $0.setSyncListener(listener: relay) }
        await reread()
        background.append(
            Task { [weak self, relay] in
                for await dismissed in relay.reports {
                    if !dismissed.isEmpty { self?.onAlertsDismissed(dismissed) }
                    await self?.reread()
                }
            })
    }

    /// Triggers a sync whenever any of the given streams emits (e.g., app activation or network
    /// recovery).
    func sync(whenever moments: [AsyncStream<Void>]) {
        background += moments.map { moments in
            Task { [weak self] in
                for await _ in moments { await self?.syncNow() }
            }
        }
    }

    private func reread() async {
        guard let state = try? await engine?.run({ $0.syncState() }) else { return }
        if self.state != state { self.state = state }
        if state.phase == .off || state.phase == .noAccount { forgetDevices() }
    }

    private func forgetDevices() {
        // Discard any in-flight device reads from the previous account.
        newestDeviceRead = deviceReads
        if devices != nil { devices = nil }
        if devicesFailure != nil { devicesFailure = nil }
    }

    // MARK: Syncing

    /// Triggers an immediate sync; errors surface in `state.trouble`.
    func syncNow() async {
        guard state.phase != .off else { return }
        try? await call { try await $0.syncNow() }
    }

    // MARK: Joining

    /// Generates a draft recovery key; it is not active until passed to an account or
    /// key-replacement method.
    func draftRecoveryKey() async throws -> RecoveryKey {
        try await run { try $0.draftRecoveryKey() }
    }

    /// Creates a sync account. Returns false if offline or busy, leaving setup in the `settingUp`
    /// phase to retry automatically.
    func createAccount(
        name: String, inviteCode: String, recoveryKey: RecoveryKey
    ) async throws -> Bool {
        let (name, code) = (name.trimmed, inviteCode.trimmed)
        do {
            try await call {
                try await $0.createSyncAccount(
                    inviteCode: code.isEmpty ? nil : code, name: name, recoveryKey: recoveryKey)
            }
            return true
        } catch let error as SyncError where error == .Offline || error == .Busy {
            await reread()
            guard state.phase == .settingUp else { throw error }
            return false
        }
    }

    func recoverAccount(recoveryKey: String, name: String) async throws {
        let name = name.trimmed
        try await call { try await $0.recoverSyncAccount(recoveryKey: recoveryKey, name: name) }
    }

    /// Generates a pairing code for an iPhone in the account to scan and approve this Mac.
    func joiningCode(name: String) async throws -> PairingAttempt {
        let name = name.trimmed
        let joining = try await call { try await $0.showJoiningCode(name: name) }
        return PairingAttempt(
            code: { joining.code() },
            check: { try await self.call { try await $0.checkJoining(joining: joining) } },
            cancel: { try? await self.call { try await $0.cancelJoining(joining: joining) } })
    }

    /// Generates an invite code for a new iPhone to scan.
    func invite() async throws -> PairingAttempt {
        let invite = try await call { try await $0.showInvite() }
        return PairingAttempt(
            code: { invite.code() },
            check: { try await self.call { try await $0.checkInvite(invite: invite) } != nil },
            cancel: { try? await self.call { try await $0.cancelInvite(invite: invite) } })
    }

    /// Joins an account using an invite code shown on a Mac. Throws immediately if the code is
    /// invalid.
    func join(with code: String, name: String) async throws -> PairingAttempt {
        let (code, name) = (code.withoutSpaces, name.trimmed)
        let joining = try await run { try $0.scanInvite(code: code, name: name) }
        return PairingAttempt(
            code: { joining.code() },
            check: { try await self.call { try await $0.checkJoining(joining: joining) } },
            cancel: { try? await self.call { try await $0.cancelJoining(joining: joining) } })
    }

    /// Parses a new Mac's pairing code without approving it yet.
    func scanMac(_ code: String) async throws -> ScannedMac {
        let code = code.withoutSpaces
        return try await run { try $0.scanMacCode(code: code) }
    }

    /// Approves a scanned Mac after explicit user confirmation.
    func approve(_ mac: ScannedMac) -> PairingAttempt {
        PairingAttempt(
            code: { nil },
            check: {
                _ = try await self.call { try await $0.approveMac(scanned: mac) }
                return true
            },
            // No server-side session to cancel; approval is atomic.
            cancel: {})
    }

    // MARK: Pushes

    /// Registers this device's push token with the server. The engine does not persist it across
    /// launches.
    func setPushToken(_ token: Data, environment: PushEnvironmentView) async throws {
        try await call { try await $0.setPushToken(token: token, environment: environment) }
    }

    /// Unregisters this device's push token when notifications are disabled.
    func removePushToken() async throws {
        try await call { try await $0.removePushToken() }
    }

    /// Passes an incoming push payload to the engine before displaying or acting on it.
    func handlePush(_ push: PushPayload) async throws -> PushResultView {
        try await call { try await $0.handlePush(payload: push.json) }
    }

    /// Looks up the event for an alert, or nil if it was removed or hasn't synced yet.
    func alertedEvent(_ alertID: String) async throws -> AlertedEventView? {
        try await run { try $0.alertedEvent(alertId: alertID) }
    }

    // MARK: Devices

    /// Reloads the device list, retaining previously loaded devices on failure.
    func loadDevices() async {
        deviceReads += 1
        let read = deviceReads
        do {
            let devices = try await call { try await $0.devices() }
            // Ignore stale responses that finished out of order.
            guard read > newestDeviceRead else { return }
            newestDeviceRead = read
            self.devices = devices
            devicesFailure = nil
        } catch {
            guard read > newestDeviceRead else { return }
            newestDeviceRead = read
            devicesFailure = UserNotice(error, during: .loadDevices)
        }
    }

    var newDevices: [DeviceView] { devices?.filter(\.isNew) ?? [] }

    /// True if no other device is in the account, or nil while the devices aren't known.
    var isOnlyDevice: Bool? { devices?.allSatisfy(\.isThisDevice) }

    /// Records that the user saw these devices. Pass only the ones that were on screen, so a
    /// device added meanwhile still gets its warning.
    func acknowledgeDevices(_ ids: [String]) async throws {
        try await call { try await $0.acknowledgeDevices(deviceIds: ids) }
        await loadDevices()
    }

    func renameThisDevice(_ name: String) async throws {
        let name = name.trimmed
        try await call { try await $0.renameThisDevice(name: name) }
        await loadDevices()
    }

    /// Removes another device. Returns false, with nothing changed, if that needs a new recovery
    /// key first. Another device can make the key necessary at any moment, so the engine may
    /// still ask for one after saying that none is needed.
    @discardableResult
    func removeDevice(_ id: String, newRecoveryKey: RecoveryKey? = nil) async throws -> Bool {
        if newRecoveryKey == nil,
            try await call({ try await $0.removalNeedsRecoveryKey(deviceId: id) })
        {
            return false
        }
        do {
            try await call {
                try await $0.removeDevice(deviceId: id, newRecoveryKey: newRecoveryKey)
            }
        } catch SyncError.NewRecoveryKeyNeeded where newRecoveryKey == nil {
            return false
        }
        await loadDevices()
        return true
    }

    // MARK: Recovery key and leaving

    func replaceRecoveryKey(with key: RecoveryKey) async throws {
        try await call { try await $0.replaceRecoveryKey(newKey: key) }
    }

    /// Signs this device out, also when it can't sync anymore. Its local data stays.
    func signOut() async throws {
        try await call { try await $0.signOutOfSyncAccount() }
        await reread()
    }

    func deleteAccount() async throws {
        try await call { try await $0.deleteSyncAccount() }
        await reread()
    }

    /// Runs synchronous engine calls that don't require the network.
    private func run<T: Sendable>(
        _ work: @escaping @Sendable (EngineClient.Engine) throws -> T
    ) async throws -> T {
        guard let engine else { throw SyncError.NoServer }
        return try await engine.run(work)
    }

    private func call<T: Sendable>(
        _ work: @escaping @Sendable (EngineClient.Engine) async throws -> T
    ) async throws -> T {
        guard let engine else { throw SyncError.NoServer }
        return try await engine.runAsync(work)
    }
}

nonisolated extension SyncState {
    static let off = SyncState(
        phase: .off, isSyncing: false, lastSyncedMs: nil, trouble: nil, attention: [])

    /// True when this device can't sync anymore, and signing out is the only thing left to do.
    var isOut: Bool { attention.contains(.signedOut) }
}

nonisolated extension SyncError {
    /// True for transient errors where retrying later may succeed.
    var passes: Bool { self == .Offline || self == .Busy || self == .SecretsUnavailable }
}

nonisolated extension String {
    fileprivate var trimmed: String { trimmingCharacters(in: .whitespacesAndNewlines) }
    /// Strips whitespace from codes entered or pasted across multiple lines.
    fileprivate var withoutSpaces: String { filter { !$0.isWhitespace } }
}

/// Bridges engine sync callbacks onto an `AsyncStream`, coalescing updates while the app is busy.
nonisolated final class SyncRelay: SyncStateListener {
    private let dismissed = Mutex<[String]>([])
    private let wakeups: AsyncStream<Void>
    private let continuation: AsyncStream<Void>.Continuation

    init() {
        (wakeups, continuation) = AsyncStream.makeStream(bufferingPolicy: .bufferingNewest(1))
    }

    func syncChanged(state: SyncState) { continuation.yield() }

    func alertsDismissed(alertIds: [String]) {
        dismissed.withLock { $0 += alertIds }
        continuation.yield()
    }

    /// Emits alert IDs dismissed on other devices on each engine notification. Consume from a
    /// single task.
    var reports: some AsyncSequence<[String], Never> & Sendable {
        wakeups.map { [self] _ in
            dismissed.withLock { dismissed in
                defer { dismissed = [] }
                return dismissed
            }
        }
    }
}

#if os(macOS)
    /// Emits when the macOS app becomes active. On iOS, `AppModel.becameActive()` handles this.
    nonisolated enum AppActivation {
        @MainActor static func events() -> AsyncStream<Void> {
            AsyncStream(bufferingPolicy: .bufferingNewest(1)) { continuation in
                let moments = NotificationCenter.default.notifications(
                    named: NSApplication.didBecomeActiveNotification
                ).map { _ in }
                let task = Task {
                    for await _ in moments { continuation.yield() }
                }
                continuation.onTermination = { _ in task.cancel() }
            }
        }
    }
#endif

/// System-reported name for this device, used as the default sync device name.
nonisolated enum DeviceName {
    @MainActor static var current: String {
        #if os(macOS)
            SCDynamicStoreCopyComputerName(nil, nil) as String? ?? String(localized: "Mac")
        #else
            UIDevice.current.name
        #endif
    }
}
