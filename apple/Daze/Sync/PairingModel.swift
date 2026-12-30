import DazeFFI
import Foundation

/// One code on the screen, whichever kind of device it lets in.
struct PairingAttempt {
    /// Nil once the code is used up.
    let code: () -> String?
    /// Whether the other device is in.
    let check: () async throws -> Bool
    /// Has the server forget the code at once.
    let cancel: () async -> Void
}

/// Shows a pairing code and waits for the other device to use it.
@Observable
final class PairingModel {
    enum Phase: Equatable {
        case preparing
        /// Show this as a QR code.
        case showing(code: String)
        /// The code is used up, and the devices are settling the rest.
        case finishing
        case done
        case failed(Failure)
    }

    struct Failure: Equatable {
        let message: String
        /// Someone else may have used the code.
        let isAlarm: Bool
    }

    private(set) var phase = Phase.preparing
    /// The last check didn't get through. It goes on by itself.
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

    /// Makes a code and waits until it is used, fails, or the task is canceled, which takes the
    /// code back. Call it again for a new code.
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
        // This task is canceled, and that mustn't cancel the goodbye.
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
