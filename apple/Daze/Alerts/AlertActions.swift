import Foundation
import UserNotifications

/// Notification action categories shared across platforms.
nonisolated extension AlertCategory {
    /// The first two actions appear inline; the rest appear in the overflow menu.
    static var all: Set<UNNotificationCategory> {
        func action(_ response: AlertResponse, _ title: String) -> UNNotificationAction {
            UNNotificationAction(identifier: response.actionID, title: title)
        }
        let standard = [
            action(
                .snooze(minutes: AlertResponse.defaultSnoozeMinutes),
                String(localized: "Snooze 5 minutes")),
            action(.dismiss, String(localized: "Dismiss")),
            action(.snooze(minutes: 15), String(localized: "Snooze 15 minutes")),
            action(.snooze(minutes: 60), String(localized: "Snooze 1 hour")),
        ]
        let untilStart = action(.snoozeUntilStart, String(localized: "Snooze until start"))
        // Closing a notification counts as dismissing the alert.
        return Set(
            [(upcoming, standard + [untilStart]), (started, standard), (pushed, standard)].map {
                UNNotificationCategory(
                    identifier: $0, actions: $1, intentIdentifiers: [],
                    options: .customDismissAction)
            })
    }
}

nonisolated extension AlertResponse {
    var actionID: String {
        switch self {
        case .open: UNNotificationDefaultActionIdentifier
        case .dismiss: "dismiss"
        case .snooze(let minutes): "snooze-\(minutes)"
        case .snoozeUntilStart: "snooze-start"
        }
    }

    init?(actionID: String) {
        switch actionID {
        case UNNotificationDefaultActionIdentifier: self = .open
        case UNNotificationDismissActionIdentifier, "dismiss": self = .dismiss
        case "snooze-start": self = .snoozeUntilStart
        default:
            guard actionID.hasPrefix("snooze-"), let minutes = Int(actionID.dropFirst(7)),
                minutes > 0
            else { return nil }
            self = .snooze(minutes: minutes)
        }
    }
}

nonisolated extension AlertPermission {
    init(_ settings: UNNotificationSettings) {
        switch settings.authorizationStatus {
        case .notDetermined: self = .notAsked
        case .denied: self = .denied
        case .provisional: self = .quiet
        case .authorized:
            #if os(macOS)
                let showsBanner = settings.alertSetting == .enabled && settings.alertStyle != .none
            #else
                let showsBanner =
                    settings.alertSetting == .enabled || settings.lockScreenSetting == .enabled
            #endif
            self = showsBanner ? .allowed : .quiet
        default: self = .allowed
        }
    }
}
