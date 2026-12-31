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
