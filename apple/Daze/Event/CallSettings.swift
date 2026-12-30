import Foundation
import Observation

/// Where calls open on this device. It depends on the installed apps, so it doesn't sync.
@Observable
final class CallSettings {
    static let shared = CallSettings()

    /// Whether calls open in the service's app when it is installed.
    var opensApps: Bool { didSet { defaults.set(opensApps, forKey: Self.opensAppsKey) } }
    /// Services that differ from `opensApps`, by service ID.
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

    /// Choosing what `opensApps` says removes the exception, so the service follows it again.
    func setOpensApp(_ opensApp: Bool, for service: String) {
        exceptions[service] = opensApp == opensApps ? nil : opensApp
    }

    private static let opensAppsKey = "CallsOpenApps"
    private static let exceptionsKey = "CallsOpenAppsExceptions"
}
