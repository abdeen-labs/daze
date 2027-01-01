import Foundation
import UserNotifications

/// Notification action categories shared across platforms.
nonisolated extension AlertCategory {
    /// Registers all notification categories. On macOS, actions appear in a single Options menu, so
    /// snooze options are grouped in ascending duration order before Dismiss.
    static var all: Set<UNNotificationCategory> {
        func action(
            _ response: AlertResponse, _ title: String, options: UNNotificationActionOptions = []
        ) -> UNNotificationAction {
            UNNotificationAction(identifier: response.actionID, title: title, options: options)
        }
        let snoozes = [
            action(
                .snooze(minutes: AlertResponse.defaultSnoozeMinutes),
                String(localized: "Snooze 5 minutes")),
            action(.snooze(minutes: 15), String(localized: "Snooze 15 minutes")),
            action(.snooze(minutes: 60), String(localized: "Snooze 1 hour")),
        ]
        let dismiss = action(.dismiss, String(localized: "Dismiss"))
        let untilStart = action(.snoozeUntilStart, String(localized: "Snooze until start"))
        // iOS requires the app to be foregrounded to open an external call URL.
        #if os(iOS)
            let join = action(.join, String(localized: "Join"), options: .foreground)
        #else
            let join = action(.join, String(localized: "Join"))
        #endif
        let categories = [
            (upcoming, snoozes + [untilStart, dismiss]), (started, snoozes + [dismiss]),
            (pushed, snoozes + [dismiss]),
            (upcomingCall, [join] + snoozes + [untilStart, dismiss]),
            (startedCall, [join] + snoozes + [dismiss]),
        ]
        // Closing a notification counts as dismissing the alert.
        return Set(
            categories.map {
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
        case .join: "join"
        }
    }

    init?(actionID: String) {
        switch actionID {
        case UNNotificationDefaultActionIdentifier: self = .open
        case UNNotificationDismissActionIdentifier, "dismiss": self = .dismiss
        case "snooze-start": self = .snoozeUntilStart
        case "join": self = .join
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
