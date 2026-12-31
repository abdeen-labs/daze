import DazeFFI
import Foundation
import Testing

@testable import Daze

@MainActor @Suite(.serialized) struct SyncRemovalTests {
    @Test func aDeviceGoesAfterOneQuestion() async throws {
        let bench = await SyncBench()
        await bench.sync.loadDevices()
        var isRemoved = false
        let calls = try await bench.calls {
            isRemoved = try await bench.sync.removeDevice("studio")
        }
        #expect(isRemoved)
        #expect(calls == [.remove("studio", withNewKey: false)])
        #expect(bench.sync.devices?.map(\.id) == ["this", "phone", "old-phone"])
    }

    @Test func aRemovalThatFailsLeavesTheDevice() async {
        let bench = await SyncBench { $0.nextFailure = .Offline }
        await bench.sync.loadDevices()
        await #expect(throws: SyncError.Offline) { try await bench.sync.removeDevice("studio") }
        #expect(bench.sync.devices?.contains { $0.id == "studio" } == true)
    }

    /// The engine may say that no new key is needed and then ask for one, when another device
    /// changed the account in between.
    @Test(arguments: [true, false])
    func aNewKeyIsShownBeforeTheDeviceGoes(isKnownBefore: Bool) async throws {
        let bench = await SyncBench {
            $0.needsNewKey = (toRemove: true, whenAsked: isKnownBefore)
        }
        await bench.sync.loadDevices()
        let studio = try #require(bench.sync.devices?.first { $0.id == "studio" })
        #expect(try await !bench.sync.removeDevice(studio.id))
        #expect(bench.sync.devices?.contains(studio) == true)

        let replacement = KeyReplacement(removing: studio, sync: bench.sync)
        await replacement.key.load()
        let key = try #require(replacement.key.key)
        let calls = await bench.calls { await replacement.finish(with: key) }
        #expect(calls == [.remove("studio", withNewKey: true)])
        #expect(replacement.isDone)
        #expect(bench.sync.devices?.contains(studio) == false)
    }

    /// The key on screen may be written down already, so a retry has to use it too.
    @Test(arguments: [true, false])
    func aFailureKeepsTheNewKeyForTheNextTry(removesDevice: Bool) async throws {
        let bench = await SyncBench { $0.needsNewKey = (toRemove: true, whenAsked: true) }
        await bench.sync.loadDevices()
        let studio = try #require(bench.sync.devices?.first { $0.id == "studio" })
        let replacement = KeyReplacement(
            removing: removesDevice ? studio : nil, sync: bench.sync)
        await replacement.key.load()
        let key = try #require(replacement.key.key)

        bench.engine.updateSync { $0.nextFailure = .Offline }
        await replacement.finish(with: key)
        #expect(!replacement.isDone)
        #expect(replacement.failure != nil)
        #expect(!replacement.isWorking)
        #expect(bench.sync.devices?.contains(studio) == true)

        await replacement.key.load()
        #expect(replacement.key.key === key)
        await replacement.finish(with: key)
        #expect(replacement.isDone)
        #expect(replacement.failure == nil)
        #expect(bench.sync.devices?.contains(studio) == !removesDevice)
    }
}

@MainActor struct SyncWordingTests {
    @Test(arguments: [
        (SyncAttention.signedOut, SyncRemedy?.some(.signOut)),
        (.recoveryKeyUsed, .replaceRecoveryKey),
        (.updateNeeded, nil),
        (.tooManyCalendars, .showCalendars),
    ])
    func everyProblemOffersWhatResolvesIt(attention: SyncAttention, remedy: SyncRemedy?) {
        #expect(SyncAttentionNotice(attention).remedy == remedy)
    }

    /// Without the devices there is no telling which ones OK would cover.
    @Test func newDevicesAreNamedBeforeTheyCanBeDismissed() {
        let notice = SyncAttentionNotice(.newDevices(names: ["Studio", ""]))
        #expect(notice.message.contains("Studio and Unnamed device were added"))
        #expect(notice.remedy == nil)
    }

    /// Someone whose code was taken has to look where the devices are listed, which a Mac that
    /// isn't in the account yet can't show.
    @Test func aTakenCodePointsToWhereTheDevicesAre() {
        let joining = UserNotice(SyncError.PairingCodeUsed, during: .joinAccount)
        #expect(joining.message.contains("On a device that’s already in the account"))
        let adding = UserNotice(SyncError.PairingCodeUsed, during: .addPhone)
        #expect(!adding.message.contains("On a device that’s already in the account"))
    }
}

/// The real engine, with a server that is never reached.
@MainActor struct SyncEngineTests {
    private nonisolated final class LockedSecrets: SecretStore {
        func get(key: String) throws -> Data? { throw SecretError.Unavailable(message: "locked") }
        func set(key: String, value: Data) throws {
            throw SecretError.Unavailable(message: "locked")
        }
        func delete(key: String) throws { throw SecretError.Unavailable(message: "locked") }
    }

    @Test func aLockedKeychainIsToldFromHavingNoAccount() async throws {
        let database = try RealEngine()
        let engine = try database.open(syncHost: "localhost:1", secrets: LockedSecrets())
        let sync = SyncModel()
        await sync.start(engine: EngineClient { engine })
        await #expect(throws: SyncError.SecretsUnavailable) {
            _ = try await sync.joiningCode(name: "Mac")
        }
    }
}

/// Against `daze-server` on this computer, only when its address is given:
/// `TEST_RUNNER_DAZE_LOCAL_SYNC_HOST=localhost:8080 xcodebuild … test`. `docs/server.md` says
/// how to run it, here with `INVITES_REQUIRED=off`.
@MainActor struct LocalServerTests {
    private nonisolated static let host =
        ProcessInfo.processInfo.environment["DAZE_LOCAL_SYNC_HOST"] ?? ""

    @Test(.enabled(if: host.hasPrefix("localhost:"))) func createsRecoversAndDeletesAnAccount()
        async throws
    {
        let databases = [try RealEngine(), try RealEngine()]
        let engines = try databases.map { try $0.open(syncHost: Self.host) }
        let (first, second) = (SyncModel(), SyncModel())
        await first.start(engine: EngineClient { engines[0] })
        await second.start(engine: EngineClient { engines[1] })

        let key = RecoveryKeyModel(sync: first)
        await key.load()
        guard case .showing(let groups) = key.phase else {
            Issue.record("No key: \(key.phase)")
            return
        }
        let isReady = try await first.createAccount(
            name: "First Mac", inviteCode: "", recoveryKey: try #require(key.key))
        #expect(isReady)
        await first.loadDevices()
        #expect(first.devices?.map(\.name) == ["First Mac"])

        try await second.recoverAccount(
            recoveryKey: groups.joined(separator: " ").lowercased(), name: "Second Mac")
        await second.loadDevices()
        #expect(Set(second.devices?.map(\.name) ?? []) == ["First Mac", "Second Mac"])
        // A device that just got in is never asked about the ones that were there before.
        #expect(second.newDevices.isEmpty)
        #expect(second.state.attention.isEmpty)
        await first.syncNow()
        await first.loadDevices()
        #expect(first.newDevices.map(\.name) == ["Second Mac"])

        // The second replaces the recovery key, so the first needs a new one to remove it.
        let newKey = RecoveryKeyModel(sync: second)
        await newKey.load()
        try await second.replaceRecoveryKey(with: try #require(newKey.key))
        await first.loadDevices()
        let other = try #require(first.devices?.first { !$0.isThisDevice })
        #expect(
            try await !first.removeDevice(other.id), "It kept a key that the second one knows")
        let removal = KeyReplacement(removing: other, sync: first)
        await removal.key.load()
        await removal.finish(with: try #require(removal.key.key))
        #expect(removal.isDone)
        #expect(first.devices?.map(\.name) == ["First Mac"])

        await second.syncNow()
        #expect(await wait { second.state.isOut })
        try await second.signOut()
        #expect(second.state.phase == .noAccount)
        try await first.deleteAccount()
        #expect(first.state.phase == .noAccount)
    }

    /// Both ways a device gets in by scanning, with the codes that the other one really shows.
    @Test(.enabled(if: host.hasPrefix("localhost:"))) func pairsByScanningBothWays() async throws {
        let databases = [try RealEngine(), try RealEngine(), try RealEngine()]
        let engines = try zip(databases, [DeviceKind.mac, .iphone, .mac]).map {
            try $0.open(syncHost: Self.host, device: $1)
        }
        let models = engines.map { _ in SyncModel() }
        for (model, engine) in zip(models, engines) {
            await model.start(engine: EngineClient { engine })
        }
        let (mac, phone, newMac) = (models[0], models[1], models[2])

        let key = RecoveryKeyModel(sync: mac)
        await key.load()
        _ = try await mac.createAccount(
            name: "Mac", inviteCode: "", recoveryKey: try #require(key.key))

        // The iPhone scans what the Mac shows.
        let invite = PairingModel(.addPhone, every: .milliseconds(50)) { try await mac.invite() }
        let inviting = Task { await invite.run() }
        let phoneCode = try await code(of: invite)
        let answer = try await phone.join(with: broken(phoneCode), name: "Phone")
        let joining = PairingModel(.joinAccount, every: .milliseconds(50)) { answer }
        await joining.run()
        #expect(joining.phase == .done)
        await inviting.value
        #expect(invite.phase == .done)
        await #expect(throws: SyncError.WrongCode) { try await phone.scanMac(phoneCode) }

        // Then it scans what a new Mac shows.
        let waiting = PairingModel(.joinAccount, every: .milliseconds(50)) {
            try await newMac.joiningCode(name: "New Mac")
        }
        let showing = Task { await waiting.run() }
        let scanned = try await phone.scanMac(broken(try await code(of: waiting)))
        let approval = PairingModel(.addMac, every: .milliseconds(50)) { phone.approve(scanned) }
        await approval.run()
        #expect(approval.phase == .done)
        await showing.value
        #expect(waiting.phase == .done)

        // Each device tells its own name with a sync, so the first Mac comes last to see the others'.
        for model in [newMac, phone, mac] {
            await model.syncNow()
            await model.loadDevices()
        }
        #expect(Set(phone.devices?.map(\.name) ?? []) == ["Mac", "Phone", "New Mac"])
        // Only the Mac that had no part in it is told about the new one.
        #expect(phone.newDevices.isEmpty)
        #expect(newMac.newDevices.isEmpty)
        #expect(mac.newDevices.map(\.name) == ["New Mac"])
        // The server takes the iPhone's token, and forgets it.
        try await phone.setPushToken(Data(repeating: 7, count: 32), environment: .development)
        try await phone.removePushToken()
        try await mac.deleteAccount()
    }

    private func code(of pairing: PairingModel) async throws -> String {
        var code: String?
        _ = await wait {
            if case .showing(let shown) = pairing.phase { code = shown }
            return code != nil
        }
        return try #require(code, "\(pairing.phase)")
    }

    /// As it looks when it was typed from the lines on the Mac.
    private func broken(_ code: String) -> String {
        code.enumerated().map { $0 % 28 == 27 ? "\($1)\n" : "\($1)" }.joined()
    }

    private func wait(until condition: () -> Bool) async -> Bool {
        for _ in 0..<300 {
            if condition() { return true }
            try? await Task.sleep(for: .milliseconds(20))
        }
        return false
    }
}
