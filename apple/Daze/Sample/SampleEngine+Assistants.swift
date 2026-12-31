#if DEBUG
    import DazeFFI
    import Foundation

    /// In-memory sample MCP assistants (does not start a local server).
    nonisolated struct SampleAssistants {
        var view = AssistantsView(
            isEnabled: false, status: .off, port: 47653, assistants: [], hiddenCalendarIds: [],
            undecidedCalendarIds: [], sharedReminderListIds: [], activity: [])

        mutating func fill(now: Date) {
            func ago(_ minutes: Int64) -> Int64 { now.ms - minutes * 60_000 }
            view.isEnabled = true
            view.status = .on
            view.assistants = [
                AssistantView(
                    id: "assistant-1", name: "Claude", access: .view, addedAtMs: ago(40_000),
                    lastUsedMs: ago(3), isConnected: true),
                AssistantView(
                    id: "assistant-2", name: "Claude Code", access: .edit, addedAtMs: ago(9_000),
                    lastUsedMs: ago(1_500), isConnected: false),
            ]
            view.hiddenCalendarIds = ["family"]
            let calls: [(Int64, String, String, Bool, Bool)] = [
                (3, "Claude", "find_free_time", false, false),
                (4, "Claude", "list_events", false, false),
                (1_500, "Claude Code", "update_event", true, false),
                (1_501, "Claude Code", "update_event", false, true),
                (1_502, "Claude Code", "search_events", false, false),
                (1_503, "Claude Code", "list_calendars", false, false),
                (1_504, "Claude Code", "list_events", false, false),
            ]
            view.activity = calls.map {
                AssistantActivityView(
                    atMs: ago($0.0), assistant: $0.1, tool: $0.2, changed: $0.3, failed: $0.4)
            }
        }
    }

    nonisolated extension SampleEngine {
        func assistants() throws -> AssistantsView { read { $0.assistants.view } }
        func startAssistants() throws {}

        func setAssistantsEnabled(enabled: Bool) throws {
            change {
                $0.assistants.view.isEnabled = enabled
                $0.assistants.view.status = enabled ? .on : .off
            }
        }

        func setAssistantsPort(port: UInt16) throws {
            change { $0.assistants.view.port = port }
        }

        func addAssistant(
            name: String, access: AssistantAccess, helperPath: String
        ) throws -> NewAssistantView {
            change { state in
                let id = state.makeID("assistant")
                state.assistants.view.assistants.append(
                    AssistantView(
                        id: id, name: name, access: access, addedAtMs: Date.now.ms,
                        lastUsedMs: nil, isConnected: false))
                let entry = """
                    "daze": {
                      "command": "\(helperPath)",
                      "env": {
                        "DAZE_MCP_PORT": "\(state.assistants.view.port)",
                        "DAZE_MCP_TOKEN": "daze_sample"
                      }
                    }
                    """
                let indented = entry.split(separator: "\n").map { "    " + $0 }
                return NewAssistantView(
                    id: id,
                    configFile:
                        "{\n  \"mcpServers\": {\n\(indented.joined(separator: "\n"))\n  }\n}",
                    configEntry: entry,
                    claudeCodeCommand:
                        "claude mcp add --scope user --env DAZE_MCP_TOKEN=daze_sample --env DAZE_MCP_PORT=\(state.assistants.view.port) --transport stdio daze -- '\(helperPath)'"
                )
            }
        }

        func setAssistantAccess(assistantId: String, access: AssistantAccess) throws {
            try change { state in
                guard
                    let index = state.assistants.view.assistants.firstIndex(where: {
                        $0.id == assistantId
                    })
                else { throw DazeError.NotFound(message: "no such assistant") }
                state.assistants.view.assistants[index].access = access
            }
        }

        func removeAssistant(assistantId: String) throws {
            change { $0.assistants.view.assistants.removeAll { $0.id == assistantId } }
        }

        func setCalendarHiddenFromAssistants(calendarId: String, hidden: Bool) throws {
            change { state in
                state.assistants.view.hiddenCalendarIds.removeAll { $0 == calendarId }
                state.assistants.view.undecidedCalendarIds.removeAll { $0 == calendarId }
                if hidden { state.assistants.view.hiddenCalendarIds.append(calendarId) }
            }
        }

        func setReminderListSharedWithAssistants(listId: String, shared: Bool) throws {
            change { state in
                state.assistants.view.sharedReminderListIds.removeAll { $0 == listId }
                if shared { state.assistants.view.sharedReminderListIds.append(listId) }
            }
        }

        func clearAssistantActivity() throws {
            change { $0.assistants.view.activity = [] }
        }
    }
#endif
