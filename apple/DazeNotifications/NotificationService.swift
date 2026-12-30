import Synchronization
import UserNotifications

/// Decrypts incoming push alert notifications on device. Falls back to the server's placeholder
/// text ("Upcoming event") if decryption fails or expires.
///
/// Runs without database or network access, reading only the shared alert key Keychain item via
/// `PushedAlertContent`.
nonisolated final class NotificationService: UNNotificationServiceExtension {
    /// Pending delivery handler guarded by a mutex because expiration can fire on another thread
    /// and the system expects exactly one callback invocation.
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
