import DazeFFI
import Foundation
import Synchronization
import os

/// The one way the app calls the engine.
///
/// The engine's methods are synchronous and must not run on the main thread. This actor
/// runs them in the background, one at a time and in the order they were made, so quickly
/// repeated commands can't overtake each other:
///
///     let calendars = try await engine.run { try $0.calendars() }
///
/// Do everything that belongs together in one closure. Take values in and out of it, never
/// the engine itself. `runAsync` is for the few methods that touch the network; other
/// calls go ahead while one waits. `runReminders` handles reminder operations on a dedicated queue.
///
/// Most callers should use `AppModel.perform`, which also surfaces errors to the user.
actor EngineClient {
    typealias Engine = any DazeEngineProtocol

    private let makeEngine: @Sendable () throws -> Engine
    private var opened: Engine?
    private let reminders = DispatchQueue(label: "dev.abdeen.calendar.reminders")

    /// `open` runs once, off the main thread, on the first call. If it throws, that call
    /// fails and the next one tries again.
    init(open: @escaping @Sendable () throws -> Engine) {
        makeEngine = open
    }

    func run<T: Sendable>(_ work: @Sendable (Engine) throws -> T) throws -> T {
        do {
            return try work(engine())
        } catch {
            Self.log(error)
            throw error
        }
    }

    func runAsync<T: Sendable>(_ work: @Sendable (Engine) async throws -> T) async throws -> T {
        do {
            return try await work(engine())
        } catch {
            Self.log(error)
            throw error
        }
    }

    /// Runs a reminder operation on a dedicated serial queue so blocking EventKit calls neither
    /// stall calendar queries nor exhaust Swift's cooperative thread pool.
    func runReminders<T: Sendable>(
        _ work: @escaping @Sendable (Engine) throws -> T
    ) async throws -> T {
        do {
            let engine = try engine()
            return try await withCheckedThrowingContinuation { continuation in
                reminders.async { continuation.resume(with: Result { try work(engine) }) }
            }
        } catch {
            Self.log(error)
            throw error
        }
    }

    private func engine() throws -> Engine {
        if let opened { return opened }
        let engine = try makeEngine()
        opened = engine
        return engine
    }

    private static let logger = Logger(subsystem: "dev.abdeen.calendar", category: "engine")

    /// Error messages can name an event or an address, so they stay private in the log.
    private static func log(_ error: any Error) {
        logger.error("Engine call failed: \(String(reflecting: error), privacy: .private)")
    }
}

/// Receives the engine's change reports on whatever thread they arrive and hands them to
/// the main actor as a stream. Reports that arrive while the app is still reloading are
/// merged into one.
nonisolated final class EngineChangeRelay: EngineListener {
    private let pending = Mutex(ChangeSet(calendars: false, events: false, alerts: false, settings: false))
    private let wakeups: AsyncStream<Void>
    private let continuation: AsyncStream<Void>.Continuation

    init() {
        (wakeups, continuation) = AsyncStream.makeStream(bufferingPolicy: .bufferingNewest(1))
    }

    func engineChanged(changes: ChangeSet) {
        pending.withLock {
            $0.calendars = $0.calendars || changes.calendars
            $0.events = $0.events || changes.events
            $0.alerts = $0.alerts || changes.alerts
            $0.settings = $0.settings || changes.settings
            $0.reminders = $0.reminders || changes.reminders
        }
        continuation.yield()
    }

    /// Change sets, merged. Iterate it from one place only.
    var changes: some AsyncSequence<ChangeSet, Never> & Sendable {
        wakeups.map { [self] _ in takePending() }
    }

    private func takePending() -> ChangeSet {
        pending.withLock { pending in
            defer { pending = ChangeSet(calendars: false, events: false, alerts: false, settings: false) }
            return pending
        }
    }
}
