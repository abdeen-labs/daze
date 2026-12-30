#if DEBUG
    import DazeFFI
    import Foundation

    /// The sample engine's account: its devices, and what the server would answer.
    ///
    /// It checks nothing and encrypts nothing. What a removal does is only good enough to look
    /// at; the rules are in `daze-crypto`.
    nonisolated struct SampleSync: Sendable {
        /// What was asked of the engine, so tests can check it.
        enum Call: Equatable, Sendable {
            case syncNow
            case create(name: String, inviteCode: String?)
            case recover(key: String, name: String)
            case leave, delete, forget
            case showJoiningCode(name: String)
            case cancelJoining
            case showInvite, cancelInvite
            case scanInvite(name: String)
            case scanMac, approveMac
            case setPushToken(Data, PushEnvironmentView)
            case removePushToken
            case handlePush(Data)
            case reviewed([String])
            case rename(String)
            case removeUnlisted(String)
            case planRemoval([String])
            case remove(keeping: [String], withNewKey: Bool)
            case abandonRemoval
            case replaceRecoveryKey
        }

        /// How a check of a pairing code goes.
        enum Check: Sendable {
            case waiting
            /// The code is used up, but the rest isn't settled.
            case used
            case joined
            case fails(SyncError)
        }

        var state = SyncState.off
        var list = DeviceListView(
            devices: [], isAlarming: false, unlisted: [], leftOut: [], keyChanges: [])
        var calls: [Call] = []
        /// What the next call but `syncNow` and `devices` fails with.
        var nextFailure: SyncError?
        /// What replacing the recovery key fails with the next time.
        var keyFailure: SyncError?
        /// The answers to the next checks of a pairing code. After them it stays as it is.
        var checks: [Check] = [.waiting, .waiting, .waiting, .waiting, .used, .joined]
        /// The next removals end with these. After them they succeed.
        var outcomes: [RemovalOutcomeView] = []
        /// What the next pushes turn out to be. After them none can be read.
        var pushes: [PushResultView] = []
        /// The events of pushed alerts that have reached this device.
        var alertedEvents: [String: AlertedEventView] = [:]
        /// Changes the plan that the sample would make.
        var adjustPlan: @Sendable (inout RemovalView) -> Void = { _ in }

        mutating func take(_ call: Call) throws {
            calls.append(call)
            if let failure = nextFailure {
                nextFailure = nil
                throw failure
            }
        }

        mutating func join(as name: String, by addedBy: AddedByView) {
            state.phase = .member
            state.lastSyncedMs = Date.now.ms
            state.trouble = nil
            state.attention = []
            if list.devices.isEmpty {
                list.devices = [
                    .sample(id: "this", name: name, by: addedBy, addedMs: Date.now.ms, isThis: true)
                ]
            }
        }

        mutating func getOut() {
            state = .off
            state.phase = .noAccount
            list = DeviceListView(
                devices: [], isAlarming: false, unlisted: [], leftOut: [], keyChanges: [])
        }

        /// The devices go, and with them those they brought in.
        func plan(removing ids: [String]) -> RemovalView {
            var leaving = Set(ids)
            for device in list.devices {
                if case .device(let by, _) = device.addedBy, leaving.contains(by), device.isNew {
                    leaving.insert(device.id)
                }
            }
            let listed = list.devices.map(ListedDeviceView.init)
            var view = RemovalView(
                isRepair: list.isAlarming,
                leaving: listed.filter { leaving.contains($0.id) },
                remaining: listed.filter { !leaving.contains($0.id) },
                unlisted: list.unlisted, inDoubt: [], wronglyRemoved: [], perhapsWronglyRemoved: [],
                recovery: list.isAlarming || ids.isEmpty ? .mustReplaceAnyway : .keep)
            adjustPlan(&view)
            return view
        }
    }

    nonisolated extension SampleEngine.State {
        /// An account with four devices, the last of them new.
        mutating func fillSync(now: Date) {
            func ago(days: Double) -> Int64 { now.ms - Int64(days * 86_400_000) }
            sync.state.phase = .member
            sync.state.lastSyncedMs = now.ms - 40_000
            sync.state.attention = [.newDevices(names: ["Alex’s Old iPhone"])]
            sync.list.devices = [
                .sample(
                    id: "this", name: "Alex’s MacBook Pro", by: .itself, addedMs: ago(days: 92),
                    isThis: true),
                .sample(
                    id: "phone", name: "Alex’s iPhone",
                    by: .device(id: "this", name: "Alex’s MacBook Pro"), addedMs: ago(days: 92),
                    kind: .iphone),
                .sample(
                    id: "studio", name: "Studio iMac",
                    by: .device(id: "phone", name: "Alex’s iPhone"), addedMs: ago(days: 31)),
                .sample(
                    id: "old-phone", name: "Alex’s Old iPhone", by: .recoveryKey,
                    addedMs: ago(days: 0.4),
                    kind: .iphone, isNew: true),
            ]
        }
    }

    nonisolated extension DeviceView {
        static func sample(
            id: String, name: String, by addedBy: AddedByView, addedMs: Int64,
            kind: DeviceKind = .mac, isThis: Bool = false, isNew: Bool = false,
            hasLeft: Bool = false
        ) -> DeviceView {
            DeviceView(
                id: id, name: name, addedBy: addedBy, addedMs: addedMs, isThisDevice: isThis,
                isNew: isNew, kind: kind, hasLeft: hasLeft)
        }
    }

    nonisolated extension ListedDeviceView {
        init(_ device: DeviceView) {
            self.init(
                id: device.id, name: device.name, addedBy: device.addedBy, addedMs: device.addedMs)
        }
    }

    // MARK: - The engine's objects, without an engine behind them

    nonisolated final class SampleRecoveryKey: RecoveryKey, @unchecked Sendable {
        static let groups = [
            "K7QM", "2XWD", "9RTA", "HB4N", "V6EJ", "PC3Y", "8GZF", "M5TK", "W2SR",
        ]

        override func text() -> String { Self.groups.joined(separator: "-") }
        override func groupsToConfirm() -> [UInt32] { [2, 6] }
        override func confirm(first: String, second: String) throws -> WrittenRecoveryKey {
            guard [first, second].map({ $0.uppercased() }) == [Self.groups[2], Self.groups[6]]
            else {
                throw SyncError.RecoveryKeyMismatch
            }
            return WrittenRecoveryKey(noHandle: .init())
        }
    }

    nonisolated final class SampleDeviceList: DeviceList, @unchecked Sendable {
        private var shown: DeviceListView?

        convenience init(_ view: DeviceListView) {
            self.init(noHandle: .init())
            shown = view
        }

        override func view() -> DeviceListView { shown! }
    }

    nonisolated final class SampleRemoval: Removal, @unchecked Sendable {
        private var shown: RemovalView?

        convenience init(_ view: RemovalView) {
            self.init(noHandle: .init())
            shown = view
        }

        override func view() -> RemovalView { shown! }
    }

    /// Shaped like a real one, so that the QR code looks right. It says nothing.
    nonisolated let sampleCode =
        "DAZE1:" + String(repeating: "SAMPLE7CODE2THAT3SAYS4NOTHING5", count: 7)

    nonisolated final class SampleJoining: JoiningDevice, @unchecked Sendable {
        var isUsed = false
        override func code() -> String? { isUsed ? nil : sampleCode }
    }

    nonisolated final class SampleInvite: PhoneInvite, @unchecked Sendable {
        var isUsed = false
        override func code() -> String? { isUsed ? nil : sampleCode }
    }
#endif
