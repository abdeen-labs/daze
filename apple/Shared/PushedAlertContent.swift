import DazeFFI
import Foundation
import UserNotifications

/// Push notification `userInfo` serialized as JSON for the engine.
nonisolated struct PushPayload: Equatable, Sendable {
    let json: Data

    init(json: Data) { self.json = json }

    /// Returns nil if `userInfo` cannot be serialized as JSON.
    init?(userInfo: [AnyHashable: Any]) {
        guard JSONSerialization.isValidJSONObject(userInfo),
            let json = try? JSONSerialization.data(withJSONObject: userInfo)
        else { return nil }
        self.json = json
    }
}

/// Notification category identifiers controlling available action buttons.
nonisolated enum AlertCategory {
    /// Includes "Snooze Until Start".
    static let upcoming = "event-upcoming"
    static let started = "event-started"
    /// The same with "Join", for an event that has a call.
    static let upcomingCall = "event-upcoming-call"
    static let startedCall = "event-started-call"
    /// Default category assigned by the server before the extension decrypts the alert.
    static let pushed = "alert"

    static func of(isUpcoming: Bool, hasCall: Bool) -> String {
        if hasCall { return isUpcoming ? upcomingCall : startedCall }
        return isUpcoming ? upcoming : started
    }
}

/// Decryption and formatting logic shared between the iOS notification service extension and tests.
nonisolated enum PushedAlertContent {
    /// Decrypts and formats notification content, or returns nil to fall back to the server's
    /// placeholder content.
    static func opened(
        _ content: UNNotificationContent, secrets: any SecretStore, now: Date = .now,
        in context: DateContext = .current
    ) -> UNNotificationContent? {
        guard let payload = PushPayload(userInfo: content.userInfo),
            let alert = try? openPushedAlert(payload: payload.json, secrets: secrets),
            let opened = content.mutableCopy() as? UNMutableNotificationContent
        else { return nil }
        fill(opened, with: alert, nowMs: now.ms, in: context)
        return opened
    }

    static func fill(
        _ content: UNMutableNotificationContent, with alert: PushedAlertView, nowMs: Int64,
        in context: DateContext
    ) {
        content.title = AlertWording.title(alert.title)
        content.body = AlertWording.body(
            alert.time.start, location: alert.location, nowMs: nowMs, in: context)
        let isUpcoming = if case .timed(let startMs, _) = alert.time { startMs > nowMs } else { false }
        content.categoryIdentifier = AlertCategory.of(
            isUpcoming: isUpcoming, hasCall: alert.call != nil)
    }
}

nonisolated extension PushedAlertTime {
    var start: AlertWording.Start {
        switch self {
        case .timed(let startMs, _): .timed(ms: startMs)
        case .allDay(let dates): .allDay(Day(dates.start))
        }
    }
}

/// Read-only `SecretStore` for the notification service extension restricted to alert decryption keys.
nonisolated final class AlertKeySecrets: SecretStore {
    private let keychain: any SecretStore

    init(
        keychain: any SecretStore = KeychainSecretStore(service: KeychainSecretStore.appService)
    ) {
        self.keychain = keychain
    }

    func get(key: String) throws -> Data? {
        guard KeychainSecretStore.sharedKeys.contains(key) else { throw Self.refusal }
        return try keychain.get(key: key)
    }

    func set(key: String, value: Data) throws { throw Self.refusal }
    func delete(key: String) throws { throw Self.refusal }

    private static var refusal: SecretError {
        .Failed(message: "the notification extension only reads the alert keys")
    }
}
