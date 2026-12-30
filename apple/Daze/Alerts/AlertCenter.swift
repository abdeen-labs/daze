import Foundation

/// Current notification authorization state for Daze.
nonisolated enum AlertPermission: Equatable, Sendable {
    /// Not read yet, or alerts are disabled in this launch (tests, previews).
    case unavailable
    case notAsked
    case denied
    /// Notifications deliver to Notification Center without banners.
    case quiet
    case allowed

    var canShow: Bool { self == .allowed || self == .quiet }
}

/// User action taken on a notification.
nonisolated enum AlertResponse: Equatable, Sendable {
    /// User clicked or tapped the notification.
    case open
    case dismiss
    case snooze(minutes: Int)
    case snoozeUntilStart
    /// Opens the event's call.
    case join

    /// Default snooze duration in minutes.
    static let defaultSnoozeMinutes = 5
}

/// Abstraction over system notifications so `AlertScheduler` can be tested without touching
/// `UNUserNotificationCenter`.
protocol AlertCenter: AnyObject {
    /// Handler for user responses. Responses received before this is set are buffered because the
    /// system may launch Daze to deliver one. `AlertTarget` is nil for summary notifications.
    var onResponse: ((AlertResponse, AlertTarget?) async -> Void)? { get set }

    func permission() async -> AlertPermission
    /// Requests notification authorization on first call and waits for the user's response.
    func requestPermission() async throws
    func post(_ notice: AlertNotice) async throws
    /// Event notifications currently on screen or in Notification Center.
    func displayed() async -> [AlertTarget]
    func withdraw(_ ids: [String])
}

/// No-op alert center used in unit tests, previews, and iOS (where alerts arrive via push; see
/// `PushedAlerts`).
final class SilentAlertCenter: AlertCenter {
    var onResponse: ((AlertResponse, AlertTarget?) async -> Void)?

    func permission() async -> AlertPermission { .unavailable }
    func requestPermission() async throws {}
    func post(_ notice: AlertNotice) async throws {}
    func displayed() async -> [AlertTarget] { [] }
    func withdraw(_ ids: [String]) {}
}
