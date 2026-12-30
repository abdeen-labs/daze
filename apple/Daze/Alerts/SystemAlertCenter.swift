#if os(macOS)
    import Foundation
    import UserNotifications

    /// Live macOS `AlertCenter` backed by `UNUserNotificationCenter`.
    final class SystemAlertCenter: NSObject, AlertCenter {
        private let center = UNUserNotificationCenter.current()
        private var waiting: [CheckedContinuation<Void, Never>] = []

        var onResponse: ((AlertResponse, AlertTarget?) async -> Void)? {
            didSet {
                guard onResponse != nil else { return }
                waiting.forEach { $0.resume() }
                waiting = []
            }
        }

        /// Must be initialized before launch finishes so macOS does not drop launch notification actions.
        override init() {
            super.init()
            center.delegate = self
            center.setNotificationCategories(AlertCategory.all)
        }

        func permission() async -> AlertPermission {
            AlertPermission(await center.notificationSettings())
        }

        func requestPermission() async throws {
            _ = try await center.requestAuthorization(options: [.alert, .sound])
        }

        func post(_ notice: AlertNotice) async throws {
            let content = UNMutableNotificationContent()
            content.title = notice.title
            content.body = notice.body
            content.threadIdentifier = notice.threadID
            content.sound = .default
            // Set `interruptionLevel = .timeSensitive` here, so that alerts get through a
            // Focus, once the app is signed with a team: it needs the entitlement
            // `com.apple.developer.usernotifications.time-sensitive`.
            if case .event(let target, let isUpcoming) = notice.kind {
                content.categoryIdentifier = AlertCategory.of(
                    isUpcoming: isUpcoming, hasCall: notice.hasCall)
                content.userInfo = target.userInfo
            }
            // Deliver immediately.
            try await center.add(
                UNNotificationRequest(identifier: notice.id, content: content, trigger: nil))
        }

        func displayed() async -> [AlertTarget] {
            await center.deliveredNotifications().compactMap {
                AlertTarget(userInfo: $0.request.content.userInfo)
            }
        }

        func withdraw(_ ids: [String]) {
            center.removeDeliveredNotifications(withIdentifiers: ids)
        }

        fileprivate func handle(_ response: AlertResponse, _ target: AlertTarget?) async {
            if onResponse == nil {
                await withCheckedContinuation { waiting.append($0) }
            }
            await onResponse?(response, target)
        }
    }

    extension SystemAlertCenter: UNUserNotificationCenterDelegate {
        /// Show alert banners even when Daze is the active app.
        nonisolated func userNotificationCenter(
            _ center: UNUserNotificationCenter, willPresent notification: UNNotification,
            withCompletionHandler completionHandler:
                @escaping (UNNotificationPresentationOptions) -> Void
        ) {
            completionHandler([.banner, .list, .sound])
        }

        nonisolated func userNotificationCenter(
            _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse
        ) async {
            let target = AlertTarget(userInfo: response.notification.request.content.userInfo)
            guard let answer = AlertResponse(actionID: response.actionIdentifier) else { return }
            await handle(answer, target)
        }
    }

    // MARK: - Notification payload serialization

    nonisolated extension AlertTarget {
        var userInfo: [String: Any] {
            ["alert": alertID, "event": eventID, "key": key, "start": NSNumber(value: startMs)]
        }

        init?(userInfo: [AnyHashable: Any]) {
            guard let alertID = userInfo["alert"] as? String,
                let eventID = userInfo["event"] as? String, let key = userInfo["key"] as? String,
                let start = userInfo["start"] as? NSNumber
            else { return nil }
            self.init(alertID: alertID, eventID: eventID, key: key, startMs: start.int64Value)
        }
    }
#endif
