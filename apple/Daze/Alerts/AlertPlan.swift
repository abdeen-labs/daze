import DazeFFI
import Foundation

/// Which event a notification is about, and the alert it came from.
nonisolated struct AlertTarget: Hashable, Sendable {
    var alertID: String
    var eventID: String
    var key: String
    /// When the event started as of the moment the alert was shown.
    var startMs: Int64
}

nonisolated extension AlertTarget {
    init(_ alert: AlertView) {
        self.init(
            alertID: alert.id, eventID: alert.eventId, key: alert.key, startMs: alert.startMs)
    }
}

/// What to do right now about the alerts the engine lists, and when to look again. Plain
/// data from plain data: `AlertScheduler` carries it out.
nonisolated struct AlertPlan: Equatable, Sendable {
    /// Alerts that get a notification each, in the order to post them.
    var show: [AlertView] = []
    /// Overdue alerts that share one notification.
    var summarize: [AlertView] = []
    /// Due alerts a newer one for the same event makes pointless. Marked delivered, not shown.
    var skip: [AlertView] = []
    /// Notifications on screen that are wrong now, because their event was deleted or moved.
    var withdraw: [String] = []
    /// The next alert to come.
    var next: AlertView?
    /// When to plan again if nothing changes before then.
    var wakeMs: Int64

    /// An alert this far past its time is overdue: the Mac couldn't show it when it was due.
    static let lateAfterMs: Int64 = 60_000
    /// Overdue alerts shown one by one. With more, the rest go into a summary.
    static let mostLateShown = 3

    /// - Parameters:
    ///   - pending: What the engine lists up to `horizonMs`, overdue alerts included.
    ///   - displayed: The notifications still on screen or in Notification Center.
    ///   - starts: When the events of `displayed` start now, by alert ID. An event that no
    ///     longer exists is missing.
    ///   - canShow: Whether notifications are allowed. While they aren't, due alerts stay
    ///     pending, so allowing them later still shows those whose event isn't over.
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

    /// Sorts what the person can still be on time for first, then what began most recently,
    /// then all-day events.
    private static func urgency(_ alert: AlertView, _ nowMs: Int64) -> (Int, Int64, String) {
        if alert.allDay != nil { return (2, alert.startMs, alert.id) }
        return alert.startMs >= nowMs
            ? (0, alert.startMs, alert.id) : (1, -alert.startMs, alert.id)
    }
}
