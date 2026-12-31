import Foundation
import Testing

@testable import Daze

/// Verifies that tests, previews, sample data, and debug launches stay isolated from real user data.
struct LaunchIsolationTests {
    @Test(
        arguments: [
            (["-DazeSampleData", "YES"], [:]),
            (["-DazeLocalSyncHost", "localhost:8080"], [:]),
            (["-DazeLocalUpdateFeed", "http://localhost:8000/appcast.xml"], [:]),
            ([], ["XCTestConfigurationFilePath": "/tmp/tests.xctestconfiguration"]),
            ([], ["XCODE_RUNNING_FOR_PREVIEWS": "1"]),
        ] as [([String], [String: String])])
    func aReleaseBuildRefusesWhatOnlyADebugBuildIsolates(
        arguments: [String], environment: [String: String]
    ) {
        #expect(
            EngineBootstrap.needsDebugBuild(
                arguments: ["Daze"] + arguments, environment: environment))
    }

    @Test func aReleaseBuildOpensForUse() {
        #expect(
            !EngineBootstrap.needsDebugBuild(
                arguments: ["Daze", "-Theme", "dark"], environment: ["HOME": "/Users/alex"]))
    }

    /// Verifies detection against the actual process environment Xcode sets for a test run.
    @Test func thisTestRunWouldBeRefused() {
        let process = ProcessInfo.processInfo
        #expect(
            EngineBootstrap.needsDebugBuild(
                arguments: process.arguments, environment: process.environment))
    }

    @Test func testsGetNoSystemCalendarsOrReminders() {
        #expect(EngineBootstrap.systemCalendars == nil)
        #expect(EngineBootstrap.systemReminders == nil)
    }

    @Test func aDebugBuildHasItsOwnIdentity() throws {
        let app = try #require(Bundle.main.bundleIdentifier)
        #expect(app.hasSuffix(".debug"))
        #expect(KeychainSecretStore.appService == app)
    }

    @Test(arguments: [
        ("localhost:8080", true), ("127.0.0.1", true), ("[::1]:8080", true),
        ("alerts.example.com", false), ("localhost.example.com:8080", false),
        ("localhost:8080@example.com", false),
    ])
    func theLocalServerMustBeOnThisComputer(host: String, isLocal: Bool) {
        #expect(EngineBootstrap.isOnThisComputer(host) == isLocal)
    }
}
