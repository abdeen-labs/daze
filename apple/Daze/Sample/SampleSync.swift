#if DEBUG
    import DazeFFI
    import Foundation

    /// The sample engine's account: its devices, and what the server would answer.
    ///
    /// Performs no validation or encryption; the actual rules live in `daze-crypto`.
    nonisolated struct SampleSync: Sendable {
        /// What was asked of the engine, so tests can check it.
        enum Call: Equatable, Sendable {
            case syncNow
            case create(name: String, inviteCode: String?)
            case recover(key: String, name: String)
            case signOut, delete
            case showJoiningCode(name: String)
            case cancelJoining
            case showInvite, cancelInvite
            case scanInvite(name: String)
            case scanMac, approveMac
            case setPushToken(Data, PushEnvironmentView)
            case removePushToken
            case handlePush(Data)
            case acknowledge([String])
            case rename(String)
            case remove(String, withNewKey: Bool)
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
        var devices: [DeviceView] = []
        var calls: [Call] = []
        /// What the next call but `syncNow` and `devices` fails with.
        var nextFailure: SyncError?
        /// Whether device removal requires a new key vs. what the pre-check reports.
        /// These differ when another device modifies the account in between.
        var needsNewKey = (toRemove: false, whenAsked: false)
        /// The answers to the next checks of a pairing code. After them it stays as it is.
        var checks: [Check] = [.waiting, .waiting, .waiting, .waiting, .used, .joined]
        /// What the next pushes turn out to be. After them none can be read.
        var pushes: [PushResultView] = []
        /// The events of pushed alerts that have reached this device.
        var alertedEvents: [String: AlertedEventView] = [:]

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
            if devices.isEmpty {
                devices = [
                    .sample(id: "this", name: name, by: addedBy, addedMs: Date.now.ms, isThis: true)
                ]
            }
        }

        mutating func getOut() {
            state = .off
            state.phase = .noAccount
            devices = []
        }

        /// Adds an attention item for any unacknowledged new devices, matching engine behavior.
        mutating func updateNewDevices() {
            state.attention.removeAll { if case .newDevices = $0 { true } else { false } }
            let names = devices.filter(\.isNew).map(\.name)
            if !names.isEmpty { state.attention.append(.newDevices(names: names)) }
        }
    }

    nonisolated extension SampleEngine.State {
        /// An account with four devices, the last of them new.
        mutating func fillSync(now: Date) {
            func ago(days: Double) -> Int64 { now.ms - Int64(days * 86_400_000) }
            sync.state.phase = .member
            sync.state.lastSyncedMs = now.ms - 40_000
            sync.devices = [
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
            sync.updateNewDevices()
        }
    }

    nonisolated extension DeviceView {
        static func sample(
            id: String, name: String, by addedBy: AddedByView, addedMs: Int64,
            kind: DeviceKind = .mac, isThis: Bool = false, isNew: Bool = false
        ) -> DeviceView {
            DeviceView(
                id: id, name: name, addedBy: addedBy, addedMs: addedMs, isThisDevice: isThis,
                isNew: isNew, kind: kind)
        }
    }

    // MARK: - The engine's objects, without an engine behind them

    nonisolated final class SampleRecoveryKey: RecoveryKey, @unchecked Sendable {
        static let groups = [
            "K7QM", "2XWD", "9RTA", "HB4N", "V6EJ", "PC3Y", "8GZF", "M5TK", "W2SR",
        ]

        override func text() -> String { Self.groups.joined(separator: "-") }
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
