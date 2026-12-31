import DazeFFI
import Foundation
import Testing

@testable import Daze

/// Getting a code by camera or by hand.
@MainActor struct CodeReaderTests {
    @MainActor final class Camera {
        var permission: CameraPermission
        let answer: Bool
        var requests = 0

        init(_ permission: CameraPermission, answer: Bool = true) {
            (self.permission, self.answer) = (permission, answer)
        }

        var access: CameraAccess {
            CameraAccess(permission: { self.permission }) {
                self.requests += 1
                return self.answer
            }
        }
    }

    @Test func asksForTheCameraOnlyWhenScanningIsChosen() async {
        let camera = Camera(.notAsked)
        let reader = CodeReader(.addMac, camera: camera.access)
        reader.type()
        #expect(camera.requests == 0)
        await reader.scan()
        #expect(camera.requests == 1)
        #expect(reader.mode == .scanning)
    }

    @Test(arguments: [CameraPermission.notAsked, .denied, .unsupported])
    func withoutACameraTheCodeIsTyped(_ permission: CameraPermission) async {
        let reader = CodeReader(.addMac, camera: Camera(permission, answer: false).access)
        await reader.scan()
        #expect(reader.mode == .typing)
        #expect(!reader.canScan)
    }

    @Test func aRefusedCodeSaysWhyAndReadingGoesOn() async {
        let reader = CodeReader(.addMac, camera: Camera(.allowed).access)
        await reader.scan()
        await reader.read("poster") { _ in throw SyncError.WrongCode }
        #expect(reader.failure != nil)
        #expect(reader.mode == .scanning)
        var accepted: [String] = []
        await reader.read("right") { accepted.append($0) }
        #expect(accepted == ["right"])
        #expect(reader.failure == nil)
        #expect(reader.mode == .ready)
    }

    /// The camera reports what it sees again while the first report is being worked on.
    @Test func looksAtOneCodeAtATime() async {
        let reader = CodeReader(.addMac, camera: Camera(.allowed).access)
        var accepted: [String] = []
        await reader.read("first") {
            accepted.append($0)
            await reader.read("second") { accepted.append($0) }
        }
        #expect(accepted == ["first"])
    }
}

/// Pairing with this device as the one that scans.
@MainActor @Suite(.serialized) struct ScanningTests {
    /// As typed: in lines and groups.
    private let typed = " " + sampleCode.prefix(40) + "\n" + sampleCode.dropFirst(40) + "\n"

    private func model(
        _ activity: EngineActivity, _ attempt: PairingAttempt
    ) -> PairingModel {
        PairingModel(activity, every: .milliseconds(5)) { attempt }
    }

    @Test func joinsWithATypedCode() async throws {
        let bench = await SyncBench.withoutAccount(checks: [.waiting, .joined])
        let calls = try await bench.calls {
            let attempt = try await bench.sync.join(with: typed, name: " Alex’s iPhone ")
            let pairing = model(.joinAccount, attempt)
            await pairing.run()
            #expect(pairing.phase == .done)
            #expect(await bench.wait { bench.sync.state.phase == .member })
        }
        // Nothing about the devices that were there before is asked, or answered unasked.
        #expect(calls == [.scanInvite(name: "Alex’s iPhone")])
        #expect(bench.sync.state.attention.isEmpty)
    }

    @Test func closingTheSheetTakesTheAnswerBack() async throws {
        let bench = await SyncBench.withoutAccount()
        let pairing = model(.joinAccount, try await bench.sync.join(with: typed, name: "Phone"))
        let run = Task { await pairing.run() }
        #expect(await bench.wait { pairing.phase == .finishing })
        run.cancel()
        #expect(await bench.wait { bench.engine.syncCalls.contains(.cancelJoining) })
    }

    @Test(arguments: [SyncError.PairingCodeUsed, .PairingNotGenuine])
    func warnsWhenSomeoneElseMayHaveTheCode(_ error: SyncError) async throws {
        let bench = await SyncBench.withoutAccount(checks: [.fails(error)])
        let pairing = model(.joinAccount, try await bench.sync.join(with: typed, name: "Phone"))
        await pairing.run()
        guard case .failed(let failure) = pairing.phase else {
            Issue.record("\(pairing.phase)")
            return
        }
        #expect(failure.isAlarm)
    }

    /// Scanning a Mac's code does not approve it. Approval is a separate step that retries
    /// automatically if the server is initially unreachable.
    @Test func aMacGetsInOnlyOnceItIsApproved() async throws {
        let bench = await SyncBench()
        let mac = try await bench.sync.scanMac(typed)
        #expect(!bench.engine.syncCalls.contains(.approveMac))
        bench.engine.change { $0.sync.nextFailure = .Offline }
        let pairing = model(.addMac, bench.sync.approve(mac))
        await pairing.run()
        #expect(pairing.phase == .done)
        #expect(bench.engine.syncCalls.count { $0 == .approveMac } == 2)
        await bench.sync.loadDevices()
        #expect(bench.sync.devices?.contains { $0.id == "new-mac" } == true)
    }
}
