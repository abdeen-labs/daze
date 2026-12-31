#if DEBUG
    import DazeFFI
    import Foundation
    import Synchronization

    /// An account for the interface to show. Without `withSync` the sample is as if Daze had been
    /// opened without a server.
    nonisolated extension SampleEngine {
        var syncCalls: [SampleSync.Call] { read { $0.sync.calls } }

        /// Changes the account and reports it, as the real engine does after a sync.
        @discardableResult
        func updateSync<T>(_ body: (inout SampleSync) throws -> T) rethrows -> T {
            var state = SyncState.off
            defer {
                if let listener = syncListener.withLock({ $0 }) {
                    DispatchQueue.global().async { [state] in listener.syncChanged(state: state) }
                }
            }
            return try change {
                defer { state = $0.sync.state }
                return try body(&$0.sync)
            }
        }

        private func ask<T>(
            _ call: SampleSync.Call, _ body: (inout SampleSync) throws -> T
        ) throws -> T {
            try updateSync { sync in
                guard sync.state.phase != .off else { throw SyncError.NoServer }
                try sync.take(call)
                return try body(&sync)
            }
        }

        func syncState() -> SyncState { read { $0.sync.state } }
        func setSyncListener(listener: (any SyncStateListener)?) {
            syncListener.withLock { $0 = listener }
        }
        func alertedEvent(alertId: String) throws -> AlertedEventView? {
            read { $0.sync.alertedEvents[alertId] }
        }

        func syncNow() async throws {
            try updateSync { sync in
                guard sync.state.phase != .off else { throw SyncError.NoServer }
                sync.calls.append(.syncNow)
                guard sync.state.phase == .member else { return }
                sync.state.lastSyncedMs = Date.now.ms
                sync.state.trouble = nil
            }
        }

        func refreshEverything() async throws {
            if syncState().phase != .off { try await syncNow() }
        }

        func draftRecoveryKey() throws -> RecoveryKey {
            guard syncState().phase != .off else { throw SyncError.NoServer }
            return SampleRecoveryKey(noHandle: .init())
        }

        func replaceRecoveryKey(newKey: RecoveryKey) async throws {
            try ask(.replaceRecoveryKey) { sync in
                if let failure = sync.keyFailure {
                    sync.keyFailure = nil
                    throw failure
                }
            }
        }

        // MARK: The account

        func createSyncAccount(
            inviteCode: String?, name: String, recoveryKey: RecoveryKey
        ) async throws {
            try updateSync { sync in
                guard sync.state.phase != .off else { throw SyncError.NoServer }
                do {
                    try sync.take(.create(name: name, inviteCode: inviteCode))
                } catch let error as SyncError where error == .Offline || error == .Busy {
                    sync.state.phase = .settingUp
                    sync.state.trouble = error == .Offline ? .offline : .serverBusy
                    throw error
                }
                sync.join(as: name, by: .itself)
            }
        }

        func recoverSyncAccount(recoveryKey: String, name: String) async throws {
            try ask(.recover(key: recoveryKey, name: name)) { $0.join(as: name, by: .recoveryKey) }
        }

        func leaveSyncAccount() async throws { try ask(.leave) { $0.getOut() } }
        func deleteSyncAccount() async throws { try ask(.delete) { $0.getOut() } }
        func forgetSyncAccount() async throws { try ask(.forget) { $0.getOut() } }

        // MARK: Pairing

        func showJoiningCode(name: String) async throws -> JoiningDevice {
            try ask(.showJoiningCode(name: name)) { _ in }
            return SampleJoining(noHandle: .init())
        }

        func checkJoining(joining: JoiningDevice) async throws -> Bool {
            try check {
                (joining as? SampleJoining)?.isUsed = true
            } joined: {
                $0.join(as: "Alex’s MacBook Pro", by: .device(id: "phone", name: "Alex’s iPhone"))
            }
        }

        func cancelJoining(joining: JoiningDevice) async throws { try ask(.cancelJoining) { _ in } }

        func showInvite() async throws -> PhoneInvite {
            try ask(.showInvite) { _ in }
            return SampleInvite(noHandle: .init())
        }

        func checkInvite(invite: PhoneInvite) async throws -> String? {
            let isIn = try check {
                (invite as? SampleInvite)?.isUsed = true
            } joined: { sync in
                let me = sync.list.devices.first(where: \.isThisDevice)
                sync.list.devices.append(
                    .sample(
                        id: "new-phone", name: "",
                        by: .device(id: me?.id ?? "", name: me?.name), addedMs: Date.now.ms,
                        kind: .iphone))
            }
            return isIn ? "new-phone" : nil
        }

        func cancelInvite(invite: PhoneInvite) async throws { try ask(.cancelInvite) { _ in } }

        private func check(
            use: () -> Void, joined: (inout SampleSync) -> Void
        ) throws -> Bool {
            let answer = change { state in
                state.sync.checks.isEmpty ? .waiting : state.sync.checks.removeFirst()
            }
            switch answer {
            case .waiting: return false
            case .used:
                use()
                return false
            case .joined:
                use()
                updateSync(joined)
                return true
            case .fails(let error):
                if !error.passes { use() }
                throw error
            }
        }

        func scanInvite(code: String, name: String) throws -> JoiningDevice {
            try scan(code, .scanInvite(name: name))
            let joining = SampleJoining(noHandle: .init())
            joining.isUsed = true
            return joining
        }

        func scanMacCode(code: String) throws -> ScannedMac {
            try scan(code, .scanMac)
            return ScannedMac(noHandle: .init())
        }

        /// There is no telling the two kinds of code apart here.
        private func scan(_ code: String, _ call: SampleSync.Call) throws {
            try ask(call) { _ in
                guard code == sampleCode else { throw SyncError.WrongCode }
            }
        }

        func approveMac(scanned: ScannedMac) async throws -> String {
            try ask(.approveMac) { sync in
                let me = sync.list.devices.first(where: \.isThisDevice)
                sync.list.devices.append(
                    .sample(
                        id: "new-mac", name: "",
                        by: .device(id: me?.id ?? "", name: me?.name), addedMs: Date.now.ms))
                return "new-mac"
            }
        }

        // MARK: Devices

        func devices() async throws -> DeviceList {
            let sync = read { $0.sync }
            guard sync.state.phase == .member || sync.state.phase == .settingUp else {
                throw SyncError.NoAccount
            }
            guard !sync.state.isOut else { throw SyncError.OutOfAccount }
            return SampleDeviceList(sync.list)
        }

        func markDevicesReviewed(list: DeviceList) async throws {
            let ids = list.view().devices.map(\.id)
            try ask(.reviewed(ids)) { sync in
                for index in sync.list.devices.indices
                where ids.contains(sync.list.devices[index].id) {
                    sync.list.devices[index].isNew = false
                }
                sync.list.leftOut = []
                sync.state.attention.removeAll {
                    switch $0 {
                    case .newDevices, .devicesLeftOut: true
                    default: false
                    }
                }
            }
        }

        func renameThisDevice(name: String) async throws {
            try ask(.rename(name)) { sync in
                for index in sync.list.devices.indices where sync.list.devices[index].isThisDevice {
                    sync.list.devices[index].name = name
                }
            }
        }

        func removeUnlistedDevice(deviceId: String) async throws {
            try ask(.removeUnlisted(deviceId)) { sync in
                sync.list.unlisted.removeAll { $0.id == deviceId }
                if sync.list.unlisted.isEmpty {
                    sync.state.attention.removeAll { $0 == .unlistedDevices }
                }
            }
        }

        func planRemoval(deviceIds: [String]) async throws -> Removal {
            try ask(.planRemoval(deviceIds)) { SampleRemoval($0.plan(removing: deviceIds)) }
        }

        func removeDevices(
            removal: Removal, confirmedIds: [String], newRecoveryKey: RecoveryKey?
        ) async throws -> RemovalOutcomeView {
            let leaving = removal.view().leaving.map(\.id)
            return try ask(.remove(keeping: confirmedIds, withNewKey: newRecoveryKey != nil)) {
                sync in
                let outcome = sync.outcomes.isEmpty ? .done : sync.outcomes.removeFirst()
                guard outcome == .done else { return outcome }
                sync.list.devices.removeAll { leaving.contains($0.id) }
                sync.list.isAlarming = false
                sync.list.unlisted = []
                sync.state.attention.removeAll {
                    switch $0 {
                    case .deviceListAlarm, .unlistedDevices, .recoveryKeyExposed, .removalNeeded,
                        .removalUnfinished:
                        true
                    default: false
                    }
                }
                return outcome
            }
        }

        func abandonRemoval() async throws {
            try ask(.abandonRemoval) { sync in
                sync.state.attention.removeAll { $0 == .removalUnfinished }
            }
        }

        // MARK: Pushes

        func setPushToken(token: Data, environment: PushEnvironmentView) async throws {
            try ask(.setPushToken(token, environment)) { _ in }
        }
        func removePushToken() async throws { try ask(.removePushToken) { _ in } }
        func handlePush(payload: Data) async throws -> PushResultView {
            try ask(.handlePush(payload)) { sync in
                guard !sync.pushes.isEmpty else { throw SyncError.Internal(message: "sample") }
                return sync.pushes.removeFirst()
            }
        }
    }
#endif
