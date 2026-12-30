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

/// The Daze account that keeps the person's devices in step: where this device stands in it,
/// the devices, and the one place that calls the engine's sync methods.
///
/// The engine is the source of truth. It reports that something changed, and the state is then
/// read anew. It also syncs by itself at launch, after changes and every few minutes; this only
/// asks for more when the app comes to the front and when the network is back.
///
/// The methods throw the engine's `SyncError`. `UserNotice` has its wording.
@Observable
final class SyncModel {
    private(set) var state = SyncState.off
    /// The devices as they were last read. Nil before that and without an account.
    private(set) var devices: DeviceListView?
    /// Why the devices couldn't be read the last time.
    private(set) var devicesFailure: UserNotice?
    /// The devices in the last removal since Daze was opened, so that one that got stuck can be
    /// planned again. The engine doesn't say which devices it was about.
    private var lastRemoval: [String] = []

    /// A sheet of the Sync page is open. Something in it may be half done, or a recovery key be
    /// on screen that isn't shown again, so nothing else may close it.
    @ObservationIgnored var isAsking = false

    /// What to propose as this device's name.
    let suggestedName: String
    /// Takes away the notifications with these identifiers.
    @ObservationIgnored var onAlertsDismissed: ([String]) -> Void = { _ in }

    @ObservationIgnored private var engine: EngineClient?
    @ObservationIgnored private let relay = SyncRelay()
    @ObservationIgnored private var background: [Task<Void, Never>] = []
    /// `devices`, in the form in which the engine takes it back.
    @ObservationIgnored private var shownList: DeviceList?
    @ObservationIgnored private var deviceReads = 0
    @ObservationIgnored private var newestDeviceRead = 0

    init(suggestedName: String = "") {
        self.suggestedName = suggestedName
    }

    isolated deinit {
        background.forEach { $0.cancel() }
    }

    // MARK: Listening

    /// Call it once, right after the engine opens.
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

    /// Syncs each time one of `moments` yields: the app comes to the front, or the network is
    /// back.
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
        // Anything still being read is about the former account.
        newestDeviceRead = deviceReads
        if devices != nil { devices = nil }
        if devicesFailure != nil { devicesFailure = nil }
        shownList = nil
        lastRemoval = []
    }

    // MARK: Syncing

    /// A failure shows in `state.trouble`.
    func syncNow() async {
        guard state.phase != .off else { return }
        try? await call { try await $0.syncNow() }
    }

    // MARK: Joining

    /// A new recovery key. Nothing uses it before it is given to one of the methods that take
    /// one.
    func draftRecoveryKey() async throws -> RecoveryKey {
        try await run { try $0.draftRecoveryKey() }
    }

    /// Returns false if the server couldn't be reached. The account is then created as soon as
    /// it can be, and the phase is `settingUp`.
    func createAccount(
        name: String, inviteCode: String, recoveryKey: WrittenRecoveryKey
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

    /// Shows a code with which an iPhone in the account lets this Mac in.
    func joiningCode(name: String) async throws -> PairingAttempt {
        let name = name.trimmed
        let joining = try await call { try await $0.showJoiningCode(name: name) }
        return PairingAttempt(
            code: { joining.code() },
            check: { try await self.call { try await $0.checkJoining(joining: joining) } },
            cancel: { try? await self.call { try await $0.cancelJoining(joining: joining) } })
    }

    /// Shows a code with which a new iPhone gets into the account.
    func invite() async throws -> PairingAttempt {
        let invite = try await call { try await $0.showInvite() }
        return PairingAttempt(
            code: { invite.code() },
            check: { try await self.call { try await $0.checkInvite(invite: invite) } != nil },
            cancel: { try? await self.call { try await $0.cancelInvite(invite: invite) } })
    }

    /// Joins with the code that a Mac in the account shows. Throws at once if this isn't one.
    func join(with code: String, name: String) async throws -> PairingAttempt {
        let (code, name) = (code.withoutSpaces, name.trimmed)
        let joining = try await run { try $0.scanInvite(code: code, name: name) }
        return PairingAttempt(
            code: { joining.code() },
            check: { try await self.call { try await $0.checkJoining(joining: joining) } },
            cancel: { try? await self.call { try await $0.cancelJoining(joining: joining) } })
    }

    /// Reads the code of a new Mac. Nothing happens before `approve`.
    func scanMac(_ code: String) async throws -> ScannedMac {
        let code = code.withoutSpaces
        return try await run { try $0.scanMacCode(code: code) }
    }

    /// Lets the Mac in. Only once the person said that they are adding it.
    func approve(_ mac: ScannedMac) -> PairingAttempt {
        PairingAttempt(
            code: { nil },
            check: {
                _ = try await self.call { try await $0.approveMac(scanned: mac) }
                return true
            },
            // Nothing is open at the server: either it is in, or it isn't.
            cancel: {})
    }

    // MARK: Pushes

    /// Where the server sends this device's alerts. The engine keeps it nowhere, so tell it at
    /// every launch.
    func setPushToken(_ token: Data, environment: PushEnvironmentView) async throws {
        try await call { try await $0.setPushToken(token: token, environment: environment) }
    }

    /// The person turned notifications off.
    func removePushToken() async throws {
        try await call { try await $0.removePushToken() }
    }

    /// Tells the engine about a push, before anything is done with it or its notification.
    func handlePush(_ push: PushPayload) async throws -> PushResultView {
        try await call { try await $0.handlePush(payload: push.json) }
    }

    /// The event of an alert, or nil if it is gone or hasn't reached this device yet.
    func alertedEvent(_ alertID: String) async throws -> AlertedEventView? {
        try await run { try $0.alertedEvent(alertId: alertID) }
    }

    // MARK: Devices

    /// Reads the devices again. A failure keeps the ones that are shown.
    func loadDevices() async {
        deviceReads += 1
        let read = deviceReads
        do {
            let list = try await call { try await $0.devices() }
            // Two reads can finish in the wrong order.
            guard read > newestDeviceRead else { return }
            newestDeviceRead = read
            shownList = list
            devices = list.view()
            devicesFailure = nil
        } catch {
            guard read > newestDeviceRead else { return }
            newestDeviceRead = read
            devicesFailure = UserNotice(error, during: .loadDevices)
        }
    }

    /// Whether there are devices to confirm at all.
    var canReviewDevices: Bool { shownList != nil }

    /// The person says that they know every device in `devices`. Never call it because the
    /// devices were merely shown: it erases what the engine has against one of them. Confirming
    /// also vouches for every change of the recovery key until then, so those are asked about
    /// first.
    func reviewDevices() async throws -> DeviceReview {
        guard let shownList else { return .notPossible }
        // Oldest first, as the engine lists them.
        let changes = shownList.view().keyChanges.map {
            RecoveryKeyChange(by: $0.by, atMs: $0.atMs)
        }
        guard changes.isEmpty else {
            return .askAboutKey(RecoveryKeyQuestion(changes: changes, list: shownList))
        }
        try await confirm(shownList)
        return .confirmed
    }

    /// The person says that all of these changes were theirs, too.
    func acceptKeyChanges(_ question: RecoveryKeyQuestion) async throws {
        try await confirm(question.list)
    }

    /// `list` is the one that the person saw, so that nothing newer is confirmed with it.
    private func confirm(_ list: DeviceList) async throws {
        try await call { try await $0.markDevicesReviewed(list: list) }
        await loadDevices()
    }

    func renameThisDevice(_ name: String) async throws {
        let name = name.trimmed
        try await call { try await $0.renameThisDevice(name: name) }
        await loadDevices()
    }

    /// Locks out a device that only the server lists. It may still have the account's keys, so
    /// go on with a removal of no device, which replaces them.
    func removeUnlistedDevice(_ id: String) async throws {
        try await call { try await $0.removeUnlistedDevice(deviceId: id) }
        await loadDevices()
    }

    var thisDeviceID: String? { devices?.devices.first { $0.isThisDevice }?.id }

    // MARK: Removing

    func planRemoval(of ids: [String]) async throws -> Removal {
        try await call { try await $0.planRemoval(deviceIds: ids) }
    }

    /// `kept` are the devices that the person was shown and agreed to keep.
    func remove(
        _ removal: Removal, of ids: [String], keeping kept: [String],
        newRecoveryKey: WrittenRecoveryKey?
    ) async throws -> RemovalOutcomeView {
        lastRemoval = ids
        let outcome = try await call {
            try await $0.removeDevices(
                removal: removal, confirmedIds: kept, newRecoveryKey: newRecoveryKey)
        }
        if outcome == .done { lastRemoval = [] }
        await loadDevices()
        return outcome
    }

    func abandonRemoval() async throws {
        try await call { try await $0.abandonRemoval() }
        lastRemoval = []
        await loadDevices()
    }

    /// The devices that a removal which got stuck was about, as far as that can be told: those
    /// chosen since Daze was opened, and those that are locked out already.
    var stuckRemoval: [String] {
        (devices?.devices ?? [])
            .filter { !$0.isThisDevice && ($0.hasLeft || lastRemoval.contains($0.id)) }
            .map(\.id)
    }

    // MARK: The recovery key and leaving

    func replaceRecoveryKey(with key: WrittenRecoveryKey) async throws {
        try await call { try await $0.replaceRecoveryKey(newKey: key) }
    }

    func leaveAccount() async throws {
        try await call { try await $0.leaveSyncAccount() }
        await reread()
    }

    func deleteAccount() async throws {
        try await call { try await $0.deleteSyncAccount() }
        await reread()
    }

    /// For a device that is out already. Everything on it stays.
    func forgetAccount() async throws {
        try await call { try await $0.forgetSyncAccount() }
        await reread()
    }

    /// For the methods that don't use the network.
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

/// What came of confirming the devices.
enum DeviceReview: Equatable {
    case confirmed
    /// Nothing is confirmed before the person says whether they did this.
    case askAboutKey(RecoveryKeyQuestion)
    /// Nothing is confirmed, because it isn't known whether the recovery key was replaced.
    case notPossible
}

/// The recovery key was replaced since the person last confirmed their devices.
struct RecoveryKeyChange: Equatable {
    /// The device that did it.
    let by: ListedDeviceView?
    let atMs: Int64
}

struct RecoveryKeyQuestion: Equatable {
    /// Oldest first, and never empty.
    let changes: [RecoveryKeyChange]
    /// The devices that the person is confirming, as they saw them.
    fileprivate let list: DeviceList

    static func == (one: Self, other: Self) -> Bool { one.list === other.list }
}

nonisolated extension SyncState {
    static let off = SyncState(
        phase: .off, isSyncing: false, lastSyncedMs: nil, trouble: nil, attention: [])

    /// The server doesn't let this device in, so everything about the account fails. All that is
    /// left to do is to forget it here.
    var isOut: Bool {
        attention.contains {
            switch $0 {
            case .removedFromAccount, .serverSaysRemoved, .notRecognized, .pairAgain: true
            default: false
            }
        }
    }
}

nonisolated extension SyncError {
    /// The same call may succeed a little later.
    var passes: Bool { self == .Offline || self == .Busy || self == .SecretsUnavailable }
}

nonisolated extension String {
    fileprivate var trimmed: String { trimmingCharacters(in: .whitespacesAndNewlines) }
    /// A code that was typed or pasted may be broken into lines and groups.
    fileprivate var withoutSpaces: String { filter { !$0.isWhitespace } }
}

/// Receives the engine's reports about sync on whatever thread they come and hands them to the
/// main actor as a stream. Ones that come while the app is still busy are merged.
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

    /// Yields the alerts dismissed on other devices, which are often none, whenever something
    /// was reported. Iterate it from one place only.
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
    /// Yields when the app comes to the front. On iPhone, `AppModel.becameActive()` is told.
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

/// What the person calls this device, to propose as its name in the account.
nonisolated enum DeviceName {
    @MainActor static var current: String {
        #if os(macOS)
            SCDynamicStoreCopyComputerName(nil, nil) as String? ?? String(localized: "Mac")
        #else
            UIDevice.current.name
        #endif
    }
}
