import DazeFFI
import Foundation

/// Displays a newly generated recovery key once and verifies the user recorded it.
///
/// The key text is read from the engine only while displayed on screen.
@Observable
final class RecoveryKeyModel {
    enum Phase: Equatable {
        case loading
        /// Displaying the key as groups of four characters.
        case showing([String])
        /// Key hidden; prompting the user to confirm two groups.
        case asking
        case failed(String)
    }

    private(set) var phase = Phase.loading
    /// 1-based indices of the two groups to confirm.
    private(set) var positions: [Int] = []
    var first = "" { didSet { mismatch = nil } }
    var second = "" { didSet { mismatch = nil } }
    /// Validation error when the entered groups don't match.
    private(set) var mismatch: String?

    @ObservationIgnored private var key: RecoveryKey?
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
            positions = key.groupsToConfirm().map { Int($0) + 1 }
            show()
        } catch {
            phase = .failed(UserNotice(error, during: .makeRecoveryKey).message)
        }
    }

    /// Displays the recovery key and clears any previous confirmation input.
    func show() {
        guard let key else { return }
        (first, second) = ("", "")
        phase = .showing(key.text().split(separator: "-").map(String.init))
    }

    func hide() {
        guard key != nil else { return }
        phase = .asking
    }

    var canConfirm: Bool { phase == .asking && !first.isEmpty && !second.isEmpty }

    /// Returns the confirmed recovery key, or nil if validation fails.
    func confirm() -> WrittenRecoveryKey? {
        guard canConfirm, let key else { return nil }
        do {
            return try key.confirm(first: first, second: second)
        } catch {
            mismatch = UserNotice(error, during: .makeRecoveryKey).message
            return nil
        }
    }
}
