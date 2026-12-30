import DazeFFI
import SwiftUI

/// Opens an event's call. Every way to join one goes through here.
@MainActor enum CallOpener {
    static func join(_ conference: ConferenceView, openURL: OpenURLAction) {
        guard let url = WebLink.url(conference.url) else { return }
        openURL(url)
    }
}

/// When an event's call can be joined.
nonisolated enum CallWindow {
    /// From 10 minutes before the start until the end.
    static func isJoinable(startMs: Int64, endMs: Int64, nowMs: Int64) -> Bool {
        nowMs >= startMs - 600_000 && nowMs < endMs
    }
}
