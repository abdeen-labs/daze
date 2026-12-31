import Foundation
import Observation

/// Per-device call opening preferences. Stored locally because available apps vary by device.
@Observable
final class CallSettings {
    static let shared = CallSettings()

    /// Whether calls default to opening in native apps when installed.
    var opensApps: Bool { didSet { defaults.set(opensApps, forKey: Self.opensAppsKey) } }
    /// Per-service overrides of `opensApps`, keyed by service ID.
    private(set) var exceptions: [String: Bool] {
        didSet { defaults.set(exceptions, forKey: Self.exceptionsKey) }
    }

    @ObservationIgnored private let defaults: UserDefaults

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        opensApps = defaults.object(forKey: Self.opensAppsKey) as? Bool ?? true
        exceptions = defaults.dictionary(forKey: Self.exceptionsKey) as? [String: Bool] ?? [:]
    }

    func opensApp(for service: String?) -> Bool {
        service.flatMap { exceptions[$0] } ?? opensApps
    }

    /// Setting a service to match `opensApps` clears its override so it tracks the default again.
    func setOpensApp(_ opensApp: Bool, for service: String) {
        exceptions[service] = opensApp == opensApps ? nil : opensApp
    }

    private static let opensAppsKey = "CallsOpenApps"
    private static let exceptionsKey = "CallsOpenAppsExceptions"
}
