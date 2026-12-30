import DazeFFI
import Foundation

/// An active pairing session for a single code.
struct PairingAttempt {
    /// The pairing code, or nil once consumed.
    let code: () -> String?
    /// Polls whether pairing has completed.
    let check: () async throws -> Bool
    /// Cancels the pairing code on the server.
    let cancel: () async -> Void
}

/// Manages the lifecycle of a pairing code until completion, failure, or cancellation.
@Observable
final class PairingModel {
    enum Phase: Equatable {
        case preparing
        /// Displaying the pairing code as a QR code.
        case showing(code: String)
        /// Code scanned; completing the key exchange.
        case finishing
        case done
        case failed(Failure)
    }

    struct Failure: Equatable {
        let message: String
        /// True if an unauthorized device may have used the code.
        let isAlarm: Bool
    }

    private(set) var phase = Phase.preparing
    /// True when the last poll failed transiently and is retrying.
    private(set) var isWaitingForServer = false

    @ObservationIgnored private let activity: EngineActivity
    @ObservationIgnored private let interval: Duration
    @ObservationIgnored private let open: () async throws -> PairingAttempt

    init(
        _ activity: EngineActivity, every interval: Duration = .seconds(1),
        open: @escaping () async throws -> PairingAttempt
    ) {
        self.activity = activity
        self.interval = interval
        self.open = open
    }

    /// Starts a pairing attempt and polls until it succeeds, fails, or is canceled. Canceling
    /// revokes the code on the server.
    func run() async {
        phase = .preparing
        isWaitingForServer = false
        let attempt: PairingAttempt
        do {
            attempt = try await open()
        } catch {
            fail(error)
            return
        }
        while !Task.isCancelled {
            let shown = attempt.code().map(Phase.showing) ?? .finishing
            if phase != shown { phase = shown }
            do {
                try await Task.sleep(for: interval)
                if try await attempt.check() {
                    phase = .done
                    return
                }
                isWaitingForServer = false
            } catch is CancellationError {
                break
            } catch let error as SyncError where error.passes {
                isWaitingForServer = true
            } catch {
                fail(error)
                return
            }
        }
        phase = .preparing
        // Detach cancellation cleanup so the canceled task doesn't abort it.
        Task { await attempt.cancel() }
    }

    private func fail(_ error: any Error) {
        let isAlarm =
            switch error as? SyncError {
            case .PairingCodeUsed, .PairingNotGenuine: true
            default: false
            }
        phase = .failed(
            Failure(message: UserNotice(error, during: activity).message, isAlarm: isAlarm))
    }
}
