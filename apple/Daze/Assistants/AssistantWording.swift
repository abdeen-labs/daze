#if os(macOS)
    import AppKit
    import DazeFFI
    import SwiftUI

    nonisolated enum AssistantWording {
        /// Human-readable label for an MCP tool call; falls back to the raw protocol tool name.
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
            case "create_reminder": String(localized: "Create reminder")
            case "complete_reminder": String(localized: "Complete reminder")
            case "find_free_time": String(localized: "Checked free time")
            case "create_event" where call.changed: String(localized: "Created an event")
            case "update_event" where call.changed: String(localized: "Edited an event")
            case "delete_event" where call.changed: String(localized: "Deleted an event")
            case "create_event": String(localized: "Create event")
            case "update_event": String(localized: "Edit event")
            case "delete_event": String(localized: "Delete event")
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
#endif
