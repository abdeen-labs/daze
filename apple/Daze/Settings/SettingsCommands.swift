import DazeFFI
import Foundation

/// Runs the settings window's commands and keeps the last failure, which the settings window
/// shows itself. `AppModel.perform` would show it over the main window, which may be closed.
@Observable
final class SettingsCommands {
    let engine: EngineClient
    var notice: UserNotice?

    init(engine: EngineClient) {
        self.engine = engine
    }

    /// Runs one engine call. Returns nil and sets `notice` if it fails.
    func perform<T: Sendable>(
        _ activity: EngineActivity,
        _ work: @escaping @Sendable (EngineClient.Engine) throws -> T
    ) async -> T? {
        do {
            return try await engine.run(work)
        } catch {
            notice = UserNotice(error, during: activity)
            return nil
        }
    }

    /// The same for a call that one of the app's models makes.
    func attempt<T>(_ activity: EngineActivity, _ work: () async throws -> T) async -> T? {
        do {
            return try await work()
        } catch {
            notice = UserNotice(error, during: activity)
            return nil
        }
    }

    /// Runs one reminder engine call on the dedicated reminder queue. Returns nil and sets `notice` on failure.
    func performReminders<T: Sendable>(
        _ activity: EngineActivity,
        _ work: @escaping @Sendable (EngineClient.Engine) throws -> T
    ) async -> T? {
        await attempt(activity) { try await engine.runReminders(work) }
    }

    /// The same for the calls that use the network.
    func performAsync<T: Sendable>(
        _ activity: EngineActivity,
        _ work: @escaping @Sendable (EngineClient.Engine) async throws -> T
    ) async -> T? {
        do {
            return try await engine.runAsync(work)
        } catch {
            notice = UserNotice(error, during: activity)
            return nil
        }
    }
}

/// Failures of the calls that fetch a calendar link.
nonisolated enum LinkFailure {
    /// What went wrong, in a sentence. For a fetch that failed, the engine's messages are a
    /// fixed set written to be shown, and say more than `UserNotice` can ("it may have moved
    /// or been deleted"). They never contain the address.
    static func message(for error: any Error, during activity: EngineActivity) -> String {
        let engineMessage: String? =
            switch error as? DazeError {
            case .Network(let message), .InvalidData(let message): sentence(message)
            default: nil
            }
        return engineMessage ?? UserNotice(error, during: activity).message
    }

    /// Nil when the message isn't a sentence, and so might not be fit to show.
    private static func sentence(_ message: String) -> String? {
        message.count > 1 && message.hasSuffix(".") ? message : nil
    }
}
