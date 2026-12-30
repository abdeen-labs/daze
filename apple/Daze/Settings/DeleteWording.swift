import DazeFFI
import Foundation

/// What deleting a calendar means, which depends on where it comes from.
enum DeleteWording {
    static func title(for calendar: CalendarView, removal: CalendarRights.Removal?) -> String {
        removal == .unsubscribe
            ? String(localized: "Unsubscribe from “\(calendar.name)”?")
            : String(localized: "Delete “\(calendar.name)”?")
    }

    static func button(removal: CalendarRights.Removal?) -> LocalizedStringResource {
        removal == .unsubscribe ? "Unsubscribe" : "Delete Calendar"
    }

    static func message(for calendar: CalendarView, removal: CalendarRights.Removal?)
        -> LocalizedStringResource
    {
        switch calendar.source {
        case .local:
            "This calendar and all of its events will be deleted permanently. You can’t undo this."
        case .link:
            "Only the subscription is removed. The calendar itself isn’t affected, but to follow it in Daze again you’ll need its link."
        case .google where removal == .unsubscribe:
            "It goes from your own list of calendars, on Google too. Others keep it, and you can subscribe again while it’s shared with you."
        case .google:
            "This calendar and all of its events will be deleted from Google, for everyone it’s shared with. You can’t undo this."
        case .iCloud:
            "This calendar and all of its events will be deleted from your account, on every device. You can’t undo this."
        }
    }
}
