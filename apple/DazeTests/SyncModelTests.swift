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

    /// Listener callbacks only signal a change; re-read state from the engine because the callback
    /// payload may be stale.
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

    /// Foreground activation triggers a sync.
    @Test func comingBackToTheFrontSyncs() async {
        let bench = await SyncBench()
        let before = bench.engine.syncCalls.count { $0 == .syncNow }
        await bench.model.becameActive()
        #expect(bench.engine.syncCalls.count { $0 == .syncNow } == before + 1)
    }

    /// Signing out clears local account state even when the device is already signed out.
    @Test(arguments: [[], [SyncAttention.signedOut]])
    func signingOutForgetsTheAccount(attention: [SyncAttention]) async throws {
        let bench = await SyncBench()
        await bench.sync.loadDevices()
        #expect(bench.sync.devices?.count == 4)
        bench.engine.updateSync { $0.state.attention = attention }
        #expect(await bench.wait { bench.sync.state.attention == attention })
        let calls = try await bench.calls { try await bench.sync.signOut() }
        #expect(calls == [.signOut])
        #expect(bench.sync.state.phase == .noAccount)
        #expect(bench.sync.devices == nil)
    }

    @Test func aSignOutThatFailsKeepsTheAccount() async {
        let bench = await SyncBench { $0.nextFailure = .Offline }
        await #expect(throws: SyncError.Offline) { try await bench.sync.signOut() }
        #expect(bench.sync.state.phase == .member)
    }

    @Test func onlyTheLastDeviceIsToldThatItNeedsTheRecoveryKey() async {
        let bench = await SyncBench()
        func message(isOut: Bool = false) -> String {
            Leaving.signOut.message(isOut: isOut, isOnlyDevice: bench.sync.isOnlyDevice)
        }
        #expect(message().contains("If this is your only device"), "Device list has not loaded yet")
        await bench.sync.loadDevices()
        #expect(!message().contains("recovery key"))
        bench.engine.updateSync { $0.devices.removeAll { !$0.isThisDevice } }
        await bench.sync.loadDevices()
        #expect(message().contains("This is your only device"))
        #expect(!message(isOut: true).contains("recovery key"))
    }

    @Test func okCoversOnlyTheDevicesThatTheWarningNames() async throws {
        let bench = await SyncBench()
        await bench.sync.loadDevices()
        let notice = SyncAttentionNotice(
            try #require(bench.sync.state.attention.first), newDevices: bench.sync.newDevices)
        #expect(notice.message.contains("Alex’s Old iPhone was added"))
        guard case .acknowledge(let ids) = notice.remedy else {
            Issue.record("Expected acknowledge remedy, got: \(String(describing: notice.remedy))")
            return
        }
        // A device joining while the notice is displayed must still receive its own notice.
        bench.engine.updateSync {
            $0.devices.append(
                .sample(id: "late", name: "Late", by: .recoveryKey, addedMs: 0, isNew: true))
        }
        let calls = try await bench.calls { try await bench.sync.acknowledgeDevices(ids) }
        #expect(calls == [.acknowledge(["old-phone"])])
        #expect(bench.sync.newDevices.map(\.id) == ["late"])
        #expect(await bench.wait { bench.sync.state.attention == [.newDevices(names: ["Late"])] })
    }

    @Test func anAccountThatCannotBeSetUpYetGoesOnByItself() async throws {
        let bench = await SyncBench.withoutAccount()
        bench.engine.updateSync { $0.nextFailure = .Offline }
        let key = SampleRecoveryKey(noHandle: .init())
        let isReady = try await bench.sync.createAccount(
            name: " Test Mac ", inviteCode: " ", recoveryKey: key)
        #expect(!isReady)
        #expect(bench.sync.state.phase == .settingUp)
        // Trim whitespace from inputs and treat a blank invite code as `nil`.
        #expect(bench.engine.syncCalls.contains(.create(name: "Test Mac", inviteCode: nil)))
    }

    @Test func aRefusedAccountIsAFailure() async throws {
        let bench = await SyncBench.withoutAccount()
        bench.engine.updateSync { $0.nextFailure = .InvalidInvite }
        let key = SampleRecoveryKey(noHandle: .init())
        await #expect(throws: SyncError.InvalidInvite) {
            try await bench.sync.createAccount(name: "Mac", inviteCode: "x", recoveryKey: key)
        }
    }
}

// MARK: - Recovery key

@MainActor struct RecoveryKeyTests {
    /// The displayed recovery key must match the key submitted to the engine.
    @Test func theKeyOnScreenIsTheOneThatIsUsed() async throws {
        let database = try RealEngine()
        let engine = try database.open(syncHost: "localhost:1")
        let model = RecoveryKeyModel { try engine.draftRecoveryKey() }
        await model.load()
        // Repeated `load()` calls must not regenerate the key.
        await model.load()
        guard case .showing(let groups) = model.phase else {
            Issue.record("Expected .showing phase, got: \(model.phase)")
            return
        }
        #expect(try #require(model.key).text() == groups.joined(separator: "-"))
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
            Issue.record("Expected .showing phase, got: \(model.phase)")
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
            Issue.record("Expected .failed phase, got: \(model.phase)")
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
            Issue.record("Expected .failed phase, got: \(model.phase)")
            return
        }
        #expect(!failure.isAlarm)
        await model.run()
        #expect(model.phase == .done)
    }

    @Test func theCodeSurvivesBeingScanned() throws {
        let text = "DAZE1:" + String(repeating: "ABCDEFGHJKMNPQRSTVWXYZ23456789", count: 7)
        let image = try #require(QRCode.image(of: text))
        // Render at display scale with the view's quiet-zone margin.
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
