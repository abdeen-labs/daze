import Synchronization
import UserNotifications

/// Shows what a pushed alert really says. The server can't read it and sends "Upcoming event"
/// instead, which stays if this fails or takes too long.
///
/// The extension has no database, no network and one Keychain item. What it does is in
/// `PushedAlertContent`, which tests reach through the app.
nonisolated final class NotificationService: UNNotificationServiceExtension {
    /// What came, until it is handed back. The system may announce the end of its patience on
    /// another thread, and takes only one answer.
    private struct Waiting: @unchecked Sendable {
        let content: UNNotificationContent
        let deliver: (UNNotificationContent) -> Void
    }

    private let waiting = Mutex<Waiting?>(nil)

    override func didReceive(
        _ request: UNNotificationRequest,
        withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void
    ) {
        let content = request.content
        waiting.withLock { $0 = Waiting(content: content, deliver: contentHandler) }
        answer(with: PushedAlertContent.opened(content, secrets: AlertKeySecrets()))
    }

    override func serviceExtensionTimeWillExpire() { answer(with: nil) }

    private func answer(with opened: UNNotificationContent?) {
        let waiting = waiting.withLock { waiting in
            defer { waiting = nil }
            return waiting
        }
        guard let waiting else { return }
        waiting.deliver(opened ?? waiting.content)
    }
}
