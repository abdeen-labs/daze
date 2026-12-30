import DazeFFI
import Foundation

/// Shows a new recovery key once and makes sure that the person has written it down.
///
/// The key's text is read from the engine only while it is on the screen, and goes nowhere
/// else.
@Observable
final class RecoveryKeyModel {
    enum Phase: Equatable {
        case loading
        /// The key, in groups of four characters.
        case showing([String])
        /// It is hidden, and the person types two of its groups.
        case asking
        case failed(String)
    }

    private(set) var phase = Phase.loading
    /// Which groups to ask for, counted from 1.
    private(set) var positions: [Int] = []
    var first = "" { didSet { mismatch = nil } }
    var second = "" { didSet { mismatch = nil } }
    /// What was typed isn't what the key says.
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

    /// Shows the key, also again if the person wants to look once more.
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

    /// The proof that the key is written down, or nil if the groups aren't right.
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
