import CoreImage
import DazeFFI
import Foundation
import Synchronization
import Testing

@testable import Daze

@MainActor @Suite(.serialized) struct SyncModelTests {
    @Test func showsWhatTheEngineReports() async {
        let bench = await SyncBench()
        #expect(bench.sync.state.phase == .member)
        bench.engine.updateSync { $0.state.trouble = .offline }
        #expect(await bench.wait { bench.sync.state.trouble == .offline })
    }

    /// The engine only counts when it says something changed: the report's own content may be
    /// old by the time it arrives.
    @Test func rereadsTheStateInsteadOfTrustingTheReport() async throws {
        let bench = await SyncBench()
        let listener = try #require(bench.engine.syncListener.withLock { $0 })
        bench.engine.change { $0.sync.state.trouble = .serverBusy }
        listener.syncChanged(state: .off)
        #expect(await bench.wait { bench.sync.state.trouble == .serverBusy })
    }

    @Test func alertsDismissedElsewhereLoseTheirNotifications() async throws {
        let bench = await SyncBench()
        let listener = try #require(bench.engine.syncListener.withLock { $0 })
        listener.alertsDismissed(alertIds: ["a"])
        listener.alertsDismissed(alertIds: ["b", "c"])
        #expect(await bench.wait { bench.center.withdrawn.count >= 3 })
        #expect(bench.center.withdrawn == ["a", "b", "c"])
    }

    @Test func syncsAtEveryMomentThatCallsForIt() async {
        let bench = await SyncBench()
        let (moments, continuation) = AsyncStream.makeStream(of: Void.self)
        bench.sync.sync(whenever: [moments])
        let before = bench.engine.syncCalls.count { $0 == .syncNow }
        continuation.yield()
        #expect(
            await bench.wait { bench.engine.syncCalls.count { $0 == .syncNow } == before + 1 })
        continuation.yield()
        #expect(
            await bench.wait { bench.engine.syncCalls.count { $0 == .syncNow } == before + 2 })
    }

    /// The iPhone's way of saying that the app is in front again.
    @Test func comingBackToTheFrontSyncs() async {
        let bench = await SyncBench()
        let before = bench.engine.syncCalls.count { $0 == .syncNow }
        await bench.model.becameActive()
        #expect(bench.engine.syncCalls.count { $0 == .syncNow } == before + 1)
    }

    @Test func leavingForgetsTheDevices() async throws {
        let bench = await SyncBench()
        await bench.sync.loadDevices()
        #expect(bench.sync.devices?.devices.count == 4)
        try await bench.sync.leaveAccount()
        #expect(bench.sync.state.phase == .noAccount)
        #expect(bench.sync.devices == nil)
    }

    @Test func confirmingTheDevicesConfirmsTheOnesOnScreen() async throws {
        let bench = await SyncBench()
        await bench.sync.loadDevices()
        // A device joins after the user opened the list; it must remain marked new.
        bench.engine.updateSync {
            $0.list.devices.append(
                .sample(id: "late", name: "Late", by: .recoveryKey, addedMs: 0, isNew: true))
        }
        let calls = try await bench.calls {
            let result = try await bench.sync.reviewDevices()
            #expect(result == .confirmed)
        }
        #expect(
            calls == [.reviewed(["this", "phone", "studio", "old-phone"])])
        #expect(bench.sync.devices?.devices.filter(\.isNew).map(\.id) == ["late"])
    }

    private static func change(by id: String, atMs: Int64) -> RecoveryKeyChange {
        RecoveryKeyChange(
            by: ListedDeviceView(id: id, name: id, addedBy: .itself, addedMs: 0), atMs: atMs)
    }

    /// Confirming devices must not implicitly approve an unreviewed recovery key change.
    @Test func everyReplacedRecoveryKeyIsAskedAboutBeforeTheDevicesAreConfirmed() async throws {
        let changes = [Self.change(by: "studio", atMs: 1), Self.change(by: "phone", atMs: 2)]
        let bench = await SyncBench {
            $0.list.keyChanges = changes.map {
                RecoveryKeyChangeView(by: $0.by, byIsMember: true, atMs: $0.atMs)
            }
        }
        await bench.sync.loadDevices()
        var review: DeviceReview?
        var calls = try await bench.calls { review = try await bench.sync.reviewDevices() }
        #expect(calls.isEmpty, "It was confirmed without a word")
        guard case .askAboutKey(let question) = review else {
            Issue.record("It isn't asked about: \(String(describing: review))")
            return
        }
        #expect(question.changes == changes)

        // A device joins while the user reviews the prompt; it must remain marked new.
        bench.engine.updateSync {
            $0.list.devices.append(
                .sample(id: "late", name: "Late", by: .recoveryKey, addedMs: 0, isNew: true))
        }
        await bench.sync.loadDevices()
        calls = try await bench.calls { try await bench.sync.acceptKeyChanges(question) }
        #expect(calls == [.reviewed(["this", "phone", "studio", "old-phone"])])
        #expect(bench.sync.devices?.devices.filter(\.isNew).map(\.id) == ["late"])
    }

    @Test func aChangeThatWasNotThePersonsRemovesWhoeverMadeIt() async {
        let bench = await SyncBench()
        await bench.sync.loadDevices()
        func removed(_ id: String) -> [String] {
            bench.sync.devicesToRemove(ifNotMine: Self.change(by: id, atMs: 1))
        }
        #expect(removed("studio") == ["studio"])
        // This Mac can't remove itself, and one that is gone can't be removed again.
        #expect(removed("this") == [])
        #expect(removed("gone") == [])
    }

    @Test func anAccountThatCannotBeSetUpYetGoesOnByItself() async throws {
        let bench = await SyncBench.withoutAccount()
        bench.engine.updateSync { $0.nextFailure = .Offline }
        let written = try SampleRecoveryKey(noHandle: .init()).confirm(
            first: "9RTA", second: "8GZF")
        let isReady = try await bench.sync.createAccount(
            name: " Test Mac ", inviteCode: " ", recoveryKey: written)
        #expect(!isReady)
        #expect(bench.sync.state.phase == .settingUp)
        // Blanks around what was typed mean nothing, and no code isn't an empty code.
        #expect(bench.engine.syncCalls.contains(.create(name: "Test Mac", inviteCode: nil)))
    }

    @Test func aRefusedAccountIsAFailure() async throws {
        let bench = await SyncBench.withoutAccount()
        bench.engine.updateSync { $0.nextFailure = .InvalidInvite }
        let written = try SampleRecoveryKey(noHandle: .init()).confirm(
            first: "9RTA", second: "8GZF")
        await #expect(throws: SyncError.InvalidInvite) {
            try await bench.sync.createAccount(name: "Mac", inviteCode: "x", recoveryKey: written)
        }
    }

    /// The engine doesn't name the devices of a removal that got stuck.
    @Test func aStuckRemovalIsKnownByWhatWasChosenAndWhoIsLockedOut() async throws {
        let bench = await SyncBench {
            $0.outcomes = [.confirmAgain]
            $0.list.devices[1].hasLeft = true
        }
        await bench.sync.loadDevices()
        #expect(bench.sync.stuckRemoval == ["phone"])
        let removal = try await bench.sync.planRemoval(of: ["studio"])
        _ = try await bench.sync.remove(
            removal, of: ["studio"], keeping: [], newRecoveryKey: nil)
        #expect(bench.sync.stuckRemoval == ["phone", "studio"])
        try await bench.sync.abandonRemoval()
        #expect(bench.sync.stuckRemoval == ["phone"])
    }
}

// MARK: - The recovery key

/// With the real engine's keys. Nothing here uses the network.
@MainActor struct RecoveryKeyFlowTests {
    private let database: RealEngine
    private let key: RecoveryKeyModel

    init() throws {
        database = try RealEngine()
        let engine = try database.open(syncHost: "localhost:1")
        key = RecoveryKeyModel { try engine.draftRecoveryKey() }
    }

    private var shown: [String]? {
        if case .showing(let groups) = key.phase { groups } else { nil }
    }

    @Test func asksForTwoGroupsOfTheKeyItShowed() async throws {
        await key.load()
        let groups = try #require(shown)
        #expect(groups.count == 9)
        #expect(!key.canConfirm)

        key.hide()
        // The key is off the screen now.
        #expect(key.phase == .asking)
        #expect(!key.canConfirm)
        key.answer(from: groups)
        #expect(key.confirm() != nil)
    }

    @Test func aWrongGroupIsNotConfirmed() async throws {
        await key.load()
        let groups = try #require(shown)
        key.hide()
        key.answer(from: groups)
        key.second = groups.first { $0 != key.second }!
        #expect(key.confirm() == nil)
        #expect(key.mismatch != nil)
        key.answer(from: groups)
        // The message is about what was typed before.
        #expect(key.mismatch == nil)
        #expect(key.confirm() != nil)
    }

    @Test func lookingAgainShowsTheSameKeyAndForgetsWhatWasTyped() async throws {
        await key.load()
        let groups = try #require(shown)
        key.hide()
        key.answer(from: groups)
        key.show()
        #expect(shown == groups)
        #expect(key.confirm() == nil)
        #expect(key.first.isEmpty && key.second.isEmpty)
    }
}

// MARK: - Pairing

@MainActor @Suite(.serialized) struct PairingModelTests {
    private func pairing(
        _ bench: SyncBench, _ activity: EngineActivity = .joinAccount
    ) -> PairingModel {
        PairingModel(activity, every: .milliseconds(5)) {
            activity == .joinAccount
                ? try await bench.sync.joiningCode(name: "Test Mac")
                : try await bench.sync.invite()
        }
    }

    @Test func takesTheCodeDownOnceItIsUsed() async {
        let bench = await SyncBench.withoutAccount(checks: [.waiting, .used])
        let model = pairing(bench)
        let task = Task { await model.run() }
        defer { task.cancel() }
        #expect(await bench.wait { if case .showing = model.phase { true } else { false } })
        #expect(await bench.wait { model.phase == .finishing })
        bench.engine.updateSync { $0.checks = [.joined] }
        #expect(await bench.wait { model.phase == .done })
        #expect(await bench.wait { bench.sync.state.phase == .member })
    }

    @Test func keepsCheckingWhileTheServerCannotBeReached() async {
        let bench = await SyncBench.withoutAccount(
            checks: [.fails(.Offline), .fails(.Busy), .fails(.SecretsUnavailable)])
        let model = pairing(bench)
        let task = Task { await model.run() }
        defer { task.cancel() }
        #expect(await bench.wait { model.isWaitingForServer })
        #expect(await bench.wait { !model.isWaitingForServer })
        guard case .showing = model.phase else {
            Issue.record("The code is gone: \(model.phase)")
            return
        }
    }

    @Test func closingTakesTheCodeBack() async {
        let bench = await SyncBench.withoutAccount()
        let model = pairing(bench)
        let task = Task { await model.run() }
        #expect(await bench.wait { if case .showing = model.phase { true } else { false } })
        task.cancel()
        #expect(await bench.wait { bench.engine.syncCalls.contains(.cancelJoining) })
    }

    @Test(arguments: [SyncError.PairingCodeUsed, .PairingNotGenuine])
    func warnsWhenSomeoneElseMayHaveUsedTheCode(error: SyncError) async {
        let bench = await SyncBench { $0.checks = [.fails(error)] }
        let model = pairing(bench, .addPhone)
        await model.run()
        guard case .failed(let failure) = model.phase else {
            Issue.record("It goes on: \(model.phase)")
            return
        }
        #expect(failure.isAlarm)
        #expect(failure.message.contains("Review your devices"))
    }

    @Test func anExpiredCodeIsNoAlarmAndANewOneCanBeMade() async {
        let bench = await SyncBench { $0.checks = [.fails(.PairingExpired), .joined] }
        let model = pairing(bench, .addPhone)
        await model.run()
        guard case .failed(let failure) = model.phase else {
            Issue.record("It goes on: \(model.phase)")
            return
        }
        #expect(!failure.isAlarm)
        await model.run()
        #expect(model.phase == .done)
    }

    @Test func theCodeSurvivesBeingScanned() throws {
        let text = "DAZE1:" + String(repeating: "ABCDEFGHJKMNPQRSTVWXYZ23456789", count: 7)
        let image = try #require(QRCode.image(of: text))
        // As large as it's shown, with the margin that the view adds.
        let side = image.width * 6
        let context = try #require(
            CGContext(
                data: nil, width: side + 80, height: side + 80, bitsPerComponent: 8, bytesPerRow: 0,
                space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.setFillColor(CGColor(gray: 1, alpha: 1))
        context.fill([CGRect(x: 0, y: 0, width: side + 80, height: side + 80)])
        context.interpolationQuality = .none
        context.draw(image, in: CGRect(x: 40, y: 40, width: side, height: side))
        let shown = try #require(context.makeImage())
        let detector = try #require(CIDetector(ofType: CIDetectorTypeQRCode, context: nil))
        let found = detector.features(in: CIImage(cgImage: shown)) as? [CIQRCodeFeature]
        #expect(found?.first?.messageString == text)
    }
}
