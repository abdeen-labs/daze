import DazeFFI
import Foundation

extension AppModel {
    /// Goes to an event's day and opens its details, for a click outside the calendar. If the
    /// event's calendar is hidden there is nothing to open them on, and only the day shows.
    func show(eventID: String, key: String, startMs: Int64) {
        go(to: clock.context.day(atMs: startMs))
        // Any click or change of period cancels this, as it does a click that waits to see
        // whether it is a double-click.
        pendingClick = Task {
            for _ in 0..<100 {
                let found = occurrences.first { $0.eventId == eventID && $0.key == key }
                if phase == .ready, let found {
                    // Let a window that was just opened lay out, or the popover has nothing
                    // to hang from.
                    try? await Task.sleep(for: .milliseconds(300))
                    guard !Task.isCancelled else { return }
                    select(found)
                    openSelectedEvent()
                    return
                }
                try? await Task.sleep(for: .milliseconds(50))
                guard !Task.isCancelled else { return }
            }
        }
    }
}
