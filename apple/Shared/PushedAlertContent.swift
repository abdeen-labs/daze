import DazeFFI
import Foundation
import UserNotifications

/// A push as the engine takes it: its `userInfo` as JSON.
nonisolated struct PushPayload: Equatable, Sendable {
    let json: Data

    init(json: Data) { self.json = json }

    /// Nil for what can't have come from a server.
    init?(userInfo: [AnyHashable: Any]) {
        guard JSONSerialization.isValidJSONObject(userInfo),
            let json = try? JSONSerialization.data(withJSONObject: userInfo)
        else { return nil }
        self.json = json
    }
}

/// The names of the notification categories, which decide the buttons.
nonisolated enum AlertCategory {
    /// Offers to snooze until the event starts.
    static let upcoming = "event-upcoming"
    static let started = "event-started"
    /// What the server gives a pushed alert, before the extension knows more about it.
    static let pushed = "alert"
}

/// Everything the iPhone's notification extension does, apart from being one. It is in the app
/// too, so that tests reach it.
nonisolated enum PushedAlertContent {
    /// The notification with what the alert really says, or nil if it can't be opened. Then the
    /// notification stays as the server sent it.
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
        if case .timed(let startMs, _) = alert.time, startMs > nowMs {
            content.categoryIdentifier = AlertCategory.upcoming
        } else {
            content.categoryIdentifier = AlertCategory.started
        }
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

/// The secrets as the notification extension sees them: the one item that opens alerts, to
/// read. It refuses everything else, whatever the engine may ask for one day.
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
