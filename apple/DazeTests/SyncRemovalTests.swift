import DazeFFI
import Foundation
import Testing

@testable import Daze

@MainActor @Suite(.serialized) struct SyncRemovalTests {
    private func removal(
        of ids: [String], _ setUp: (inout SampleSync) -> Void = { _ in }
    ) async -> (SyncBench, RemovalModel) {
        let bench = await SyncBench(setUp)
        await bench.sync.loadDevices()
        let model = RemovalModel(removing: ids, sync: bench.sync)
        await model.plan()
        return (bench, model)
    }

    @Test func showsWhatTheEngineListsAndConfirmsExactlyThat() async {
        let (bench, model) = await removal(of: ["old-phone"])
        #expect(model.view?.leaving.map(\.id) == ["old-phone"])
        #expect(model.view?.remaining.map(\.id) == ["this", "phone", "studio"])
        // The person is asked about the others, not about the Mac in front of them.
        #expect(model.others.map(\.id) == ["phone", "studio"])

        await model.goOn()
        #expect(model.phase == .reviewing, "It went on without the person's word")
        model.knowsAll = true
        let calls = await bench.calls { await model.goOn() }
        #expect(calls == [.remove(keeping: ["this", "phone", "studio"], withNewKey: false)])
        #expect(model.phase == .done)
        #expect(bench.sync.devices?.devices.map(\.id) == ["this", "phone", "studio"])
    }

    @Test func aDeviceThePersonDoesNotKnowGoesTooAndEverythingIsAskedAgain() async {
        let (bench, model) = await removal(of: ["old-phone"])
        model.knowsAll = true
        let calls = await bench.calls { await model.alsoRemove("studio") }
        #expect(calls == [.planRemoval(["old-phone", "studio"])])
        #expect(model.view?.remaining.map(\.id) == ["this", "phone"])
        #expect(!model.knowsAll)
        #expect(!model.canAlsoRemove("this"), "This Mac can't remove itself")
    }

    @Test func aRepairNeedsANewKeyBeforeAnythingIsRemoved() async {
        let (bench, model) = await removal(of: []) { $0.list.isAlarming = true }
        #expect(model.view?.isRepair == true)
        model.knowsAll = true
        var calls = await bench.calls { await model.goOn() }
        #expect(calls.isEmpty)
        #expect(model.phase == .writingKey)

        let key = model.recoveryKey!
        key.hide()
        key.answer(from: SampleRecoveryKey.groups)
        calls = await bench.calls { await model.finish(with: key.confirm()!) }
        #expect(
            calls == [
                .remove(keeping: ["this", "phone", "studio", "old-phone"], withNewKey: true)
            ])
        #expect(model.phase == .done)
        #expect(!model.hasUnsettledKey)
    }

    @Test func asksWhetherAKeyChangeWasThePersonsAndOffersToRemoveWhoDidIt() async {
        let (bench, model) = await removal(of: ["old-phone"]) {
            $0.adjustPlan = { view in
                if let studio = view.remaining.first(where: { $0.id == "studio" }) {
                    view.recovery = .askAboutChange(by: studio, atMs: 0)
                } else {
                    view.recovery = .mustReplace(by: nil, atMs: 0)
                }
            }
        }
        model.knowsAll = true
        #expect(!model.canGoOn, "The question wasn't answered")
        model.ownsChange = true
        #expect(model.canGoOn)
        #expect(!model.needsNewKey)

        #expect(model.suspect?.id == "studio")
        await model.alsoRemove("studio")
        #expect(model.needsNewKey)
        #expect(model.suspect == nil)
        #expect(bench.engine.syncCalls.last == .planRemoval(["old-phone", "studio"]))
    }

    /// The person wrote a new key down. Having them write a second one would leave two papers.
    @Test func aChangeMeanwhileAsksAgainAndKeepsTheNewKey() async {
        let (bench, model) = await removal(of: ["old-phone"]) {
            $0.outcomes = [.confirmAgain]
            $0.adjustPlan = { $0.recovery = .mustReplaceAnyway }
        }
        model.knowsAll = true
        await model.goOn()
        let key = model.recoveryKey!
        key.hide()
        key.answer(from: SampleRecoveryKey.groups)
        // Another device removes it first.
        bench.engine.updateSync { $0.list.devices.removeAll { $0.id == "old-phone" } }
        await model.finish(with: key.confirm()!)
        #expect(model.phase == .reviewing)
        #expect(model.changedMeanwhile)
        #expect(!model.knowsAll)
        #expect(model.requested.isEmpty, "It would ask for a device that's gone")

        model.knowsAll = true
        await model.goOn()
        #expect(model.phase == .done)
        #expect(
            bench.engine.syncCalls.last
                == .remove(
                    keeping: ["this", "phone", "studio"], withNewKey: true))
    }

    /// The plan needed a new key, the person wrote one down, and the next plan needs none. The
    /// removal then doesn't install it, so the sheet must not say it works before it does.
    @Test func aWrittenKeyThatTheLastPlanDoesNotNeedIsPutInForceAnyway() async {
        let (bench, model) = await removal(of: ["old-phone"]) {
            $0.outcomes = [.confirmAgain]
            $0.adjustPlan = { $0.recovery = .mustReplaceAnyway }
        }
        model.knowsAll = true
        await model.goOn()
        let key = model.recoveryKey!
        key.hide()
        key.answer(from: SampleRecoveryKey.groups)
        bench.engine.updateSync { $0.adjustPlan = { _ in } }
        await model.finish(with: key.confirm()!)
        #expect(!model.needsNewKey)
        #expect(model.hasUnsettledKey)

        model.knowsAll = true
        bench.engine.updateSync { $0.keyFailure = .Offline }
        var calls = await bench.calls { await model.goOn() }
        #expect(
            calls == [
                .remove(keeping: ["this", "phone", "studio"], withNewKey: false),
                .replaceRecoveryKey,
            ])
        #expect(!model.installedNewKey, "It says that a key works which doesn't")
        #expect(model.hasUnsettledKey)
        guard case .keyNotInstalled = model.phase else {
            Issue.record("The failure isn't shown: \(model.phase)")
            return
        }

        calls = await bench.calls { await model.installWrittenKey() }
        #expect(calls == [.replaceRecoveryKey])
        #expect(model.phase == .done)
        #expect(model.installedNewKey)
        #expect(!model.hasUnsettledKey)
    }

    @Test func anOrdinaryRemovalSaysNothingAboutANewKey() async {
        let (bench, model) = await removal(of: ["old-phone"])
        model.knowsAll = true
        await model.goOn()
        #expect(model.phase == .done)
        #expect(!model.installedNewKey)
        #expect(!bench.engine.syncCalls.contains(.replaceRecoveryKey))
    }

    @Test func offlineItGoesOnByItselfAndTheOldKeyIsStillNeeded() async {
        let (bench, model) = await removal(of: []) {
            $0.adjustPlan = { $0.recovery = .mustReplaceAnyway }
        }
        model.knowsAll = true
        await model.goOn()
        let key = model.recoveryKey!
        key.hide()
        key.answer(from: SampleRecoveryKey.groups)
        bench.engine.updateSync { $0.nextFailure = .Offline }
        await model.finish(with: key.confirm()!)
        #expect(model.phase == .goesOnLater)
        #expect(model.hasUnsettledKey)
    }

    @Test func leavingTheLastDeviceIsToldApart() {
        func list(_ devices: [DeviceView]) -> DeviceListView {
            DeviceListView(
                devices: devices, isAlarming: false, unlisted: [], leftOut: [], keyChanges: [])
        }
        let me = DeviceView.sample(id: "a", name: "", by: .itself, addedMs: 0, isThis: true)
        let other = DeviceView.sample(id: "b", name: "", by: .itself, addedMs: 0)
        let gone = DeviceView.sample(id: "c", name: "", by: .itself, addedMs: 0, hasLeft: true)
        #expect(LeavingAdvice(list([me, other])) == .othersFinish)
        #expect(LeavingAdvice(list([me, gone])) == .lastOne)
        #expect(LeavingAdvice(nil) == .unknown)
    }
}

@MainActor struct SyncWordingTests {
    @Test(arguments: [
        (SyncAttention.deviceListAlarm, [SyncRemedy.repairList, .confirmDevices]),
        (.unlistedDevices, []),
        (.recoveryKeyExposed, [.replaceKeys]),
        (.removedFromAccount, [.forgetAccount]),
        (.serverSaysRemoved, [.forgetAccount]),
        (.notRecognized, [.forgetAccount]),
        (.pairAgain, [.forgetAccount]),
        (.removalNeeded, [.removeLeftDevice]),
        (.removalUnfinished, [.abandonRemoval]),
        (.devicesLeftOut(names: ["Mac"]), [.confirmDevices]),
        (.newDevices(names: ["Mac"]), [.confirmDevices]),
        (.updateNeeded, []),
        (.tooManyCalendars, [.showCalendars]),
    ])
    func everyProblemOffersWhatResolvesIt(attention: SyncAttention, remedies: [SyncRemedy]) {
        #expect(SyncAttentionNotice(attention).remedies == remedies)
    }

    @Test func aRemovalOnlyTheServerClaimsIsNotStatedAsFact() {
        let claimed = SyncAttentionNotice(.serverSaysRemoved)
        #expect(claimed.title.contains("Server Says"))
        #expect(claimed.message.contains("Only the server claims this"))
        #expect(
            SyncAttentionNotice(.removedFromAccount).message.contains("your devices removed it"))
    }

    @Test func duringAnAlarmAnUnlistedDeviceMayBeThePersons() {
        #expect(!SyncAttentionNotice(.unlistedDevices).message.contains("may be your own"))
        #expect(
            SyncAttentionNotice(.unlistedDevices, duringAlarm: true).message
                .contains("may be your own"))
    }

    @Test func namesNewDevicesEvenWithoutAName() {
        let message = SyncAttentionNotice(.newDevices(names: ["Studio", ""])).message
        #expect(message.contains("Studio and Unnamed device"))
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
        key.hide()
        key.answer(from: groups)
        let isReady = try await first.createAccount(
            name: "First Mac", inviteCode: "", recoveryKey: try #require(key.confirm()))
        #expect(isReady)
        await first.loadDevices()
        #expect(first.devices?.devices.map(\.name) == ["First Mac"])

        try await second.recoverAccount(
            recoveryKey: groups.joined(separator: " ").lowercased(), name: "Second Mac")
        await second.loadDevices()
        #expect(Set(second.devices?.devices.map(\.name) ?? []) == ["First Mac", "Second Mac"])
        await first.syncNow()
        await first.loadDevices()
        #expect(first.devices?.devices.count == 2)

        // The second replaces the recovery key, which the first has to be asked about before
        // it confirms anything.
        let newKey = RecoveryKeyModel(sync: second)
        await newKey.load()
        guard case .showing(let newGroups) = newKey.phase else { return }
        newKey.hide()
        newKey.answer(from: newGroups)
        try await second.replaceRecoveryKey(with: try #require(newKey.confirm()))
        await first.loadDevices()
        let review = try await first.reviewDevices()
        guard case .askAboutKey(let question) = review else {
            Issue.record("The replaced key isn't asked about: \(review)")
            return
        }
        #expect(question.changes.map(\.by?.name) == ["Second Mac"])
        #expect(first.devices?.devices.contains(where: \.isNew) == true)

        // The first removes the second, which has replaced the key, so a new one is needed.
        let removal = RemovalModel(
            removing: first.devices!.devices.filter { !$0.isThisDevice }.map(\.id), sync: first)
        await removal.plan()
        removal.knowsAll = true
        removal.ownsChange = true
        #expect(removal.view?.remaining.map(\.name) == ["First Mac"])
        await removal.goOn()
        let lastKey = try #require(removal.recoveryKey, "It kept a key that the second one knows")
        guard case .showing(let lastGroups) = lastKey.phase else { return }
        lastKey.hide()
        lastKey.answer(from: lastGroups)
        await removal.finish(with: try #require(lastKey.confirm()))
        #expect(removal.phase == .done)
        #expect(removal.installedNewKey)
        #expect(first.devices?.devices.map(\.name) == ["First Mac"])

        await second.syncNow()
        #expect(await wait { second.state.isOut })
        try await second.forgetAccount()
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
        guard case .showing(let groups) = key.phase else {
            Issue.record("No key: \(key.phase)")
            return
        }
        key.hide()
        key.answer(from: groups)
        _ = try await mac.createAccount(
            name: "Mac", inviteCode: "", recoveryKey: try #require(key.confirm()))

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

        // Each device tells its own name with a sync.
        for model in [mac, newMac, phone] { await model.syncNow() }
        await phone.loadDevices()
        #expect(
            Set(phone.devices?.devices.map(\.name) ?? []) == ["Mac", "Phone", "New Mac"])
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
