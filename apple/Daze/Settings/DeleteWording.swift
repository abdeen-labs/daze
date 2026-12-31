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
        removal == .unsubscribe ? "Unsubscribe" : "Delete calendar"
    }

    static func message(for calendar: CalendarView, removal: CalendarRights.Removal?)
        -> LocalizedStringResource
    {
        switch calendar.source {
        // Birthdays can't be deleted.
        case .local, .birthdays:
            "This calendar and all its events will be permanently deleted."
        case .link:
            "Removes the subscription from Daze. The remote calendar isn’t affected."
        case .google where removal == .unsubscribe:
            "Removes this calendar from your list in Daze and Google. Other people’s access isn’t affected."
        case .google:
            "Permanently deletes this calendar and all its events from Google for everyone."
        case .iCloud:
            "Permanently deletes this calendar and all its events from iCloud on all devices."
        }
    }
}
