import DazeFFI
import Foundation

/// Prepared notification payload ready to post.
nonisolated struct AlertNotice: Equatable, Sendable {
    enum Kind: Equatable, Sendable {
        /// Notification for a single event. `isUpcoming` adds a "Snooze Until Start" action.
        case event(AlertTarget, isUpcoming: Bool)
        /// Summary combining multiple overdue alerts.
        case summary
    }

    var id: String
    var title: String
    var body: String
    /// Thread identifier used by Notification Center to group notifications.
    var threadID: String
    var kind: Kind
    /// Adds a "Join" action.
    var hasCall = false
}

nonisolated extension AlertNotice {
    init(_ alert: AlertView, nowMs: Int64, in context: DateContext) {
        id = alert.id
        title = AlertWording.title(alert)
        body = AlertWording.body(alert, nowMs: nowMs, in: context)
        threadID = alert.eventId
        kind = .event(
            AlertTarget(alert), isUpcoming: alert.allDay == nil && alert.startMs > nowMs)
        hasCall = alert.conferenceUrl != nil
    }

    /// Summary notification for alerts that became due while notifications could not be shown.
    init(summarizing alerts: [AlertView], nowMs: Int64) {
        id = "summary-\(nowMs)"
        title = String(
            localized: "\(alerts.count) more alerts",
            comment: "Notification title. The alerts came due while the Mac was asleep.")
        body = alerts.map(AlertWording.title).formatted(.list(type: .and, width: .standard))
        threadID = "summary"
        kind = .summary
    }
}
