import Foundation

/// Whether Daze may show notifications.
nonisolated enum AlertPermission: Equatable, Sendable {
    /// Not read yet, or this launch doesn't deliver alerts (tests, previews).
    case unavailable
    case notAsked
    case denied
    /// Notifications go straight to Notification Center, without a banner.
    case quiet
    case allowed

    var canShow: Bool { self == .allowed || self == .quiet }
}

/// What the person did with a notification.
nonisolated enum AlertResponse: Equatable, Sendable {
    /// Clicked it.
    case open
    case dismiss
    case snooze(minutes: Int)
    case snoozeUntilStart

    /// What the plain Snooze button does.
    static let defaultSnoozeMinutes = 5
}

/// Where notifications go. A protocol so that the scheduler's logic is tested without the
/// system's notification center, which belongs to the person at the Mac.
protocol AlertCenter: AnyObject {
    /// Receives answers. Ones that arrive before this is set wait for it, because the system
    /// can launch Daze just to deliver one. The target is nil for a summary.
    var onResponse: ((AlertResponse, AlertTarget?) async -> Void)? { get set }

    func permission() async -> AlertPermission
    /// Shows the system's permission request the first time. Returns once it is answered.
    func requestPermission() async throws
    func post(_ notice: AlertNotice) async throws
    /// The event notifications still on screen or in Notification Center.
    func displayed() async -> [AlertTarget]
    func withdraw(_ ids: [String])
}

/// Delivers nothing and never touches the system: for unit tests, previews and the iPhone,
/// whose alerts come from the server; see `PushedAlerts`.
final class SilentAlertCenter: AlertCenter {
    var onResponse: ((AlertResponse, AlertTarget?) async -> Void)?

    func permission() async -> AlertPermission { .unavailable }
    func requestPermission() async throws {}
    func post(_ notice: AlertNotice) async throws {}
    func displayed() async -> [AlertTarget] { [] }
    func withdraw(_ ids: [String]) {}
}
