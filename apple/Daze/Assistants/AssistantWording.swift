#if os(macOS)
    import AppKit
    import DazeFFI
    import SwiftUI

    nonisolated enum AssistantWording {
        /// What a tool call did. New tools show their protocol name until they have words here.
        static func title(of call: AssistantActivityView) -> String {
            switch call.tool {
            case "list_calendars": String(localized: "Listed calendars")
            case "list_events": String(localized: "Read events")
            case "search_events": String(localized: "Searched events")
            case "get_event": String(localized: "Read an event")
            case "list_reminders": String(localized: "Read reminders")
            case "search_reminders": String(localized: "Searched reminders")
            case "create_reminder" where call.changed: String(localized: "Created a reminder")
            case "complete_reminder" where call.changed: String(localized: "Completed a reminder")
            case "create_reminder": String(localized: "Tried to create a reminder")
            case "complete_reminder": String(localized: "Tried to complete a reminder")
            case "find_free_time": String(localized: "Looked for free time")
            case "create_event" where call.changed: String(localized: "Created an event")
            case "update_event" where call.changed: String(localized: "Changed an event")
            case "delete_event" where call.changed: String(localized: "Deleted an event")
            case "create_event": String(localized: "Tried to create an event")
            case "update_event": String(localized: "Tried to change an event")
            case "delete_event": String(localized: "Tried to delete an event")
            default: call.tool
            }
        }

        static func name(of access: AssistantAccess) -> LocalizedStringKey {
            switch access {
            case .view: "Can view"
            case .edit: "Can view and edit"
            }
        }
    }

    extension NSPasteboard {
        /// Copies text that holds a key. It stays on this Mac instead of going to the user's
        /// other devices, and clipboard managers that respect the mark don't keep it.
        func copySecret(_ text: String) {
            prepareForNewContents(with: .currentHostOnly)
            setString(text, forType: .string)
            setString("", forType: NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType"))
        }
    }
#endif
