import DazeFFI
import Foundation

/// Identifies the event occurrence and alert associated with a notification.
nonisolated struct AlertTarget: Hashable, Sendable {
    var alertID: String
    var eventID: String
    var key: String
    /// Event start timestamp when the alert was posted.
    var startMs: Int64
}

nonisolated extension AlertTarget {
    init(_ alert: AlertView) {
        self.init(
            alertID: alert.id, eventID: alert.eventId, key: alert.key, startMs: alert.startMs)
    }
}

/// Pure scheduling plan computed from current engine alerts and executed by `AlertScheduler`.
nonisolated struct AlertPlan: Equatable, Sendable {
    /// Alerts to post individually, in posting order.
    var show: [AlertView] = []
    /// Overdue alerts collapsed into a single summary notification.
    var summarize: [AlertView] = []
    /// Superseded due alerts for the same occurrence; marked delivered without posting.
    var skip: [AlertView] = []
    /// Delivered notification IDs to withdraw because their event moved or was deleted.
    var withdraw: [String] = []
    /// Next upcoming alert, if any.
    var next: AlertView?
    /// Wall-clock timestamp for the next scheduled replan.
    var wakeMs: Int64

    /// Grace window before a missed alert is classified as overdue (e.g., after sleep).
    static let lateAfterMs: Int64 = 60_000
    /// Maximum number of overdue alerts shown individually before summarizing the remainder.
    static let mostLateShown = 3

    /// - Parameters:
    ///   - pending: Engine alerts up to `horizonMs`, including overdue alerts.
    ///   - displayed: Notifications currently on screen or in Notification Center.
    ///   - starts: Current event start timestamps keyed by alert ID; deleted events are omitted.
    ///   - canShow: Whether notification delivery is permitted. When false, due alerts remain
    ///     pending so enabling notifications later still delivers alerts for ongoing/upcoming events.
    init(
        nowMs: Int64, horizonMs: Int64, pending: [AlertView], displayed: [AlertTarget],
        starts: [String: Int64], canShow: Bool
    ) {
        next = pending.filter { $0.fireAtMs > nowMs }.min { $0.fireAtMs < $1.fireAtMs }
        wakeMs = min(next?.fireAtMs ?? horizonMs, horizonMs)

        if canShow {
            var newest: [AlertView] = []
            for alerts in Dictionary(
                grouping: pending.filter { $0.fireAtMs <= nowMs }, by: Occurrence.init
            ).values {
                let sorted = alerts.sorted { ($0.fireAtMs, $0.id) > ($1.fireAtMs, $1.id) }
                newest.append(sorted[0])
                skip += sorted.dropFirst()
            }
            skip.sort { ($0.fireAtMs, $0.id) < ($1.fireAtMs, $1.id) }

            let onTime = newest.filter { nowMs - $0.fireAtMs <= Self.lateAfterMs }
                .sorted { ($0.fireAtMs, $0.id) < ($1.fireAtMs, $1.id) }
            var late = newest.filter { nowMs - $0.fireAtMs > Self.lateAfterMs }
                .sorted { Self.urgency($0, nowMs) < Self.urgency($1, nowMs) }
            // A summary of one alert would only hide it.
            if late.count > Self.mostLateShown + 1 {
                summarize = Array(late.dropFirst(Self.mostLateShown))
                late = Array(late.prefix(Self.mostLateShown))
            }
            // The last one posted ends up on top.
            show = late.reversed() + onTime
        }

        // Posting under the same identifier replaces a notification, so don't also remove it.
        let replaced = Set(show.map(\.id))
        withdraw = displayed.filter { starts[$0.alertID] != $0.startMs }
            .map(\.alertID)
            .filter { !replaced.contains($0) }
    }

    private struct Occurrence: Hashable {
        let eventID: String
        let key: String

        init(_ alert: AlertView) {
            eventID = alert.eventId
            key = alert.key
        }
    }

    /// Prioritizes events the user can still make on time, then recently started events, then
    /// all-day events.
    private static func urgency(_ alert: AlertView, _ nowMs: Int64) -> (Int, Int64, String) {
        if alert.allDay != nil { return (2, alert.startMs, alert.id) }
        return alert.startMs >= nowMs
            ? (0, alert.startMs, alert.id) : (1, -alert.startMs, alert.id)
    }
}
