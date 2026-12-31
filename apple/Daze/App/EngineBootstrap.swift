import DazeFFI
import Foundation
import os

/// Configures which engine implementation and storage paths the app uses for the current launch.
nonisolated enum EngineBootstrap {
    /// Returns the `EngineClient` for this launch; the engine opens lazily on first use.
    static func makeClient() -> EngineClient {
        #if DEBUG
            // Unit tests and previews are hosted in the app. Never let them touch the real
            // database.
            if isAutomated {
                return EngineClient { SampleEngine(empty: true) }
            }
            if UserDefaults.standard.bool(forKey: "DazeSampleData") {
                return EngineClient {
                    SampleEngine(
                        alertsSoon: true, withGoogle: true, withSync: true, withReminders: true)
                }
            }
        #endif
        return EngineClient { try openEngine() }
    }

    /// UserDefaults suite for this launch; tests, previews, and sample data use an isolated suite.
    static var defaults: UserDefaults {
        #if DEBUG
            if isAutomated || UserDefaults.standard.bool(forKey: "DazeSampleData") {
                return UserDefaults(suiteName: "dev.abdeen.calendar.sample") ?? .standard
            }
        #endif
        return .standard
    }

    /// EventKit calendar bridge. Nil in tests and sample data so they never access user calendars.
    static let systemCalendars: SystemCalendarBridge? = {
        #if DEBUG
            if isAutomated || UserDefaults.standard.bool(forKey: "DazeSampleData") {
                return nil
            }
        #endif
        return SystemCalendarBridge(store: EventKitStore())
    }()

    /// EventKit reminder bridge. Nil in tests and sample data so they never access user reminders.
    static let systemReminders: SystemReminderBridge? = {
        #if DEBUG
            if isAutomated || UserDefaults.standard.bool(forKey: "DazeSampleData") {
                return nil
            }
        #endif
        return SystemReminderBridge(store: EventKitReminderStore())
    }()

    @MainActor static func makeRemindersConnection() -> RemindersConnection {
        #if DEBUG
            if !isAutomated, UserDefaults.standard.bool(forKey: "DazeSampleData") {
                return RemindersConnection(bridge: nil, state: .connected)
            }
        #endif
        return RemindersConnection(bridge: systemReminders)
    }

    /// The client ID comes from the build setting `DAZE_GOOGLE_CLIENT_ID`; see docs/google.md.
    /// Tests, previews, and sample data never reach Google.
    @MainActor static func makeGoogleAccounts() -> GoogleAccounts {
        #if DEBUG
            if isAutomated { return GoogleAccounts(clientID: nil) }
            if UserDefaults.standard.bool(forKey: "DazeSampleData") {
                return GoogleAccounts(clientID: "sample", browser: SampleSignInBrowser())
            }
        #endif
        let id = Bundle.main.object(forInfoDictionaryKey: "DazeGoogleClientID") as? String ?? ""
        return GoogleAccounts(clientID: id.isEmpty ? nil : id, browser: SystemSignInBrowser())
    }

    @MainActor static func makeSync() -> SyncModel {
        #if DEBUG
            if isAutomated { return SyncModel() }
            if UserDefaults.standard.bool(forKey: "DazeSampleData") {
                return SyncModel(suggestedName: "Alex’s MacBook Pro")
            }
        #endif
        return SyncModel(suggestedName: DeviceName.current)
    }

    /// Sync server host configured via the `DAZE_SYNC_HOST` build setting.
    private static var syncHost: String? {
        let host = Bundle.main.object(forInfoDictionaryKey: "DazeSyncHost") as? String ?? ""
        return host.isEmpty ? nil : host
    }

    #if DEBUG
        /// Local sync server from `-DazeLocalSyncHost localhost:8080`, using an isolated
        /// database and Keychain service.
        private static var localSyncHost: String? {
            UserDefaults.standard.volatileDomain(forName: UserDefaults.argumentDomain)[
                "DazeLocalSyncHost"] as? String
        }
    #endif

    private static func openEngine() throws -> any DazeEngineProtocol {
        #if DEBUG
            if let localSyncHost {
                return try openEngine(
                    folder: "Daze Local Server", host: localSyncHost,
                    secrets: KeychainSecretStore(service: "dev.abdeen.calendar.local-server"))
            }
        #endif
        return try openEngine(folder: "Daze", host: syncHost, secrets: KeychainSecretStore())
    }

    private static func openEngine(
        folder name: String, host: String?, secrets: KeychainSecretStore
    ) throws -> any DazeEngineProtocol {
        let folder = URL.applicationSupportDirectory.appending(
            path: name, directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        #if os(macOS)
            let device = DeviceKind.mac
        #else
            let device = DeviceKind.iphone
        #endif
        var config = EngineConfig(
            databasePath: folder.appending(path: "daze.sqlite").path(percentEncoded: false),
            deviceZone: TimeZone.current.identifier,
            syncServer: host.map { SyncServerConfig(host: $0, device: device) })
        let engine: DazeEngine
        do {
            engine = try DazeEngine.open(config: config, secrets: secrets)
        } catch DazeError.InvalidInput where host != nil {
            // An invalid sync host URL should not prevent opening the local database. Other errors
            // may be transient, and falling back without a sync server would disable sync until
            // restart.
            config.syncServer = nil
            engine = try DazeEngine.open(config: config, secrets: secrets)
            logger.error("DAZE_SYNC_HOST isn't a host name, so sync is off")
        }
        if let systemCalendars {
            do {
                try engine.setSystemCalendars(store: systemCalendars)
            } catch {
                // Retry on the next store change notification; non-iCloud calendars can still load.
                logger.error("iCloud calendars: \(String(reflecting: error), privacy: .private)")
            }
        }
        if let systemReminders { engine.setSystemReminders(store: systemReminders) }
        #if os(macOS)
            do {
                try engine.startAssistants()
            } catch {
                // Assistants settings surfaces the startup error and allows retrying.
                logger.error("Assistants: \(String(reflecting: error), privacy: .private)")
            }
        #endif
        return engine
    }

    private static let logger = Logger(subsystem: "dev.abdeen.calendar", category: "engine")

    /// True when running under unit tests or previews, where the app should not auto-start.
    static var isAutomated: Bool {
        #if DEBUG
            isHostingTests
                || ProcessInfo.processInfo.environment["XCODE_RUNNING_FOR_PREVIEWS"] == "1"
        #else
            false
        #endif
    }

    #if DEBUG
        static var isHostingTests: Bool {
            ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil
        }
    #endif
}
