import DazeFFI
import Foundation

extension AppModel {
    /// Navigates to an event's day and opens its detail popover (e.g., from a notification or menu
    /// bar click). If the event's calendar is hidden, navigates to the day only.
    func show(eventID: String, key: String, startMs: Int64) {
        go(to: clock.context.day(atMs: startMs))
        // Canceled by any user click or period navigation.
        pendingClick = Task {
            for _ in 0..<100 {
                let found = occurrences.first { $0.eventId == eventID && $0.key == key }
                if phase == .ready, let found {
                    // Allow a newly opened window to complete layout before presenting the popover.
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
