#if os(iOS)
    import UserNotifications

    /// The iPhone's notification center. It hands the notifications of pushed alerts to
    /// `PushedAlerts`.
    final class SystemPushCenter: NSObject, PushCenter {
        private let center = UNUserNotificationCenter.current()
        /// Starts the engine if need be, and returns what decides about pushes. A tap or a
        /// button can be what launched Daze.
        private let alerts: () async -> PushedAlerts?

        /// Create it before the app finishes launching, or the system drops the response that
        /// launched it.
        init(alerts: @escaping () async -> PushedAlerts?) {
            self.alerts = alerts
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

        func withdraw(_ ids: [String]) {
            center.removeDeliveredNotifications(withIdentifiers: ids)
        }

        fileprivate func shouldShow(_ push: PushPayload) async -> Bool {
            await alerts()?.shouldShow(push) ?? true
        }

        fileprivate func respond(_ response: AlertResponse, to push: PushPayload) async {
            await alerts()?.respond(response, to: push)
        }
    }

    extension SystemPushCenter: UNUserNotificationCenterDelegate {
        // Both stay on the main actor. The system is told of the end where the method ends, and
        // UIKit stops the app if that is not on the main thread.
        func userNotificationCenter(
            _ center: UNUserNotificationCenter, willPresent notification: UNNotification
        ) async -> UNNotificationPresentationOptions {
            if let push = PushPayload(userInfo: notification.request.content.userInfo),
                await !shouldShow(push)
            {
                return []
            }
            return [.banner, .list, .sound]
        }

        func userNotificationCenter(
            _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse
        ) async {
            guard let answer = AlertResponse(actionID: response.actionIdentifier),
                let push = PushPayload(
                    userInfo: response.notification.request.content.userInfo)
            else { return }
            await respond(answer, to: push)
        }
    }
#endif
