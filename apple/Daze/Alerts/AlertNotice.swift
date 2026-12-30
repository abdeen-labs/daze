import DazeFFI
import Foundation

/// One notification, ready to post.
nonisolated struct AlertNotice: Equatable, Sendable {
    enum Kind: Equatable, Sendable {
        /// About one event. `isUpcoming` offers to snooze until it starts.
        case event(AlertTarget, isUpcoming: Bool)
        /// Several overdue alerts in one.
        case summary
    }

    var id: String
    var title: String
    var body: String
    /// Notification Center groups notifications that share this.
    var threadID: String
    var kind: Kind
}

nonisolated extension AlertNotice {
    init(_ alert: AlertView, nowMs: Int64, in context: DateContext) {
        id = alert.id
        title = AlertWording.title(alert)
        body = AlertWording.body(alert, nowMs: nowMs, in: context)
        threadID = alert.eventId
        kind = .event(
            AlertTarget(alert), isUpcoming: alert.allDay == nil && alert.startMs > nowMs)
    }

    /// One notification for alerts that came due while none could be shown.
    init(summarizing alerts: [AlertView], nowMs: Int64) {
        id = "summary-\(nowMs)"
        title = String(
            localized: "\(alerts.count) More Alerts",
            comment: "Notification title. The alerts came due while the Mac was asleep.")
        body = alerts.map(AlertWording.title).formatted(.list(type: .and, width: .standard))
        threadID = "summary"
        kind = .summary
    }
}
