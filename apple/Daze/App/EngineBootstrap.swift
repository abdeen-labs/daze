import DazeFFI
import Foundation
import os

/// Decides which engine the app runs on and where its data lives.
nonisolated enum EngineBootstrap {
    /// The client for this launch. Opening happens on the client's first call.
    static func makeClient() -> EngineClient {
        #if DEBUG
            // Unit tests are hosted in the app. Never let them touch the real database.
            if isHostingTests {
                return EngineClient { SampleEngine(empty: true) }
            }
            if UserDefaults.standard.bool(forKey: "DazeSampleData") {
                return EngineClient { SampleEngine(alertsSoon: true, withGoogle: true, withSync: true) }
            }
        #endif
        return EngineClient { try openEngine() }
    }

    /// The system's calendars. Nil in tests and on sample data, which must never reach the
    /// person's own.
    static let systemCalendars: SystemCalendarBridge? = {
        #if DEBUG
            if isAutomated || UserDefaults.standard.bool(forKey: "DazeSampleData") {
                return nil
            }
        #endif
        return SystemCalendarBridge(store: EventKitStore())
    }()

    /// The client ID comes from the build setting `DAZE_GOOGLE_CLIENT_ID`; see docs/google.md.
    /// Tests and sample data never reach Google.
    @MainActor static func makeGoogleAccounts() -> GoogleAccounts {
        #if DEBUG
            if isHostingTests { return GoogleAccounts(clientID: nil) }
            if UserDefaults.standard.bool(forKey: "DazeSampleData") {
                return GoogleAccounts(clientID: "sample", browser: SampleSignInBrowser())
            }
        #endif
        let id = Bundle.main.object(forInfoDictionaryKey: "DazeGoogleClientID") as? String ?? ""
        return GoogleAccounts(clientID: id.isEmpty ? nil : id, browser: SystemSignInBrowser())
    }

    @MainActor static func makeSync() -> SyncModel {
        #if DEBUG
            if isHostingTests { return SyncModel() }
            if UserDefaults.standard.bool(forKey: "DazeSampleData") {
                return SyncModel(suggestedName: "Alex’s MacBook Pro")
            }
        #endif
        return SyncModel(suggestedName: DeviceName.current)
    }

    /// The sync server this build was made for, from the build setting `DAZE_SYNC_HOST`.
    private static var syncHost: String? {
        let host = Bundle.main.object(forInfoDictionaryKey: "DazeSyncHost") as? String ?? ""
        return host.isEmpty ? nil : host
    }

    #if DEBUG
        /// A server on this computer, from the launch argument `-DazeLocalSyncHost
        /// localhost:8080`. Such a run has a database and Keychain items of its own, so that
        /// what is tried out can't end up among the person's.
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
        } catch where host != nil {
            // An address that can't be one mustn't keep the calendars from opening.
            config.syncServer = nil
            engine = try DazeEngine.open(config: config, secrets: secrets)
            logger.error("DAZE_SYNC_HOST isn't a host name, so sync is off")
        }
        if let systemCalendars {
            do {
                try engine.setSystemCalendars(store: systemCalendars)
            } catch {
                // The next change notice tries again. The other calendars don't need it.
                logger.error("iCloud calendars: \(String(reflecting: error), privacy: .private)")
            }
        }
        return engine
    }

    private static let logger = Logger(subsystem: "dev.abdeen.calendar", category: "engine")

    /// Unit tests and previews run inside the app, which then must not start by itself.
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
