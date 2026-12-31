import DazeFFI
import Foundation

/// Generates and displays a new recovery key once so the user can save it.
///
/// The key is kept in memory only and does not take effect until submitted to the engine.
@Observable
final class RecoveryKeyModel {
    enum Phase: Equatable {
        case loading
        /// Displaying the key as groups of four characters.
        case showing([String])
        case failed(String)
    }

    private(set) var phase = Phase.loading
    /// Generated recovery key ready to be activated by the caller.
    private(set) var key: RecoveryKey?

    @ObservationIgnored private let draft: () async throws -> RecoveryKey

    init(draft: @escaping () async throws -> RecoveryKey) { self.draft = draft }

    convenience init(sync: SyncModel) {
        self.init { try await sync.draftRecoveryKey() }
    }

    func load() async {
        guard key == nil else { return }
        phase = .loading
        do {
            let key = try await draft()
            self.key = key
            phase = .showing(key.text().split(separator: "-").map(String.init))
        } catch {
            phase = .failed(UserNotice(error, during: .makeRecoveryKey).message)
        }
    }
}

/// Presents a new recovery key and activates it, either standalone or while removing a device.
///
/// Retries reuse the same key because the user may have already saved it and the failed request
/// may have reached the server.
@Observable
final class KeyReplacement {
    let key: RecoveryKeyModel
    /// Device whose removal requires a new recovery key, or nil for a standalone key replacement.
    let device: DeviceView?
    private(set) var isWorking = false
    private(set) var isDone = false
    private(set) var failure: String?

    @ObservationIgnored private let sync: SyncModel

    init(removing device: DeviceView? = nil, sync: SyncModel) {
        self.device = device
        self.sync = sync
        key = RecoveryKeyModel(sync: sync)
    }

    func finish(with newKey: RecoveryKey) async {
        guard !isWorking else { return }
        isWorking = true
        defer { isWorking = false }
        do {
            if let device {
                try await sync.removeDevice(device.id, newRecoveryKey: newKey)
            } else {
                try await sync.replaceRecoveryKey(with: newKey)
            }
            failure = nil
            isDone = true
        } catch {
            let activity = device == nil ? EngineActivity.replaceRecoveryKey : .removeDevice
            failure = UserNotice(error, during: activity).message
        }
    }
}
