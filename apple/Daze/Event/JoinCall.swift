import DazeFFI
import SwiftUI

extension OccurrenceView {
    /// Returns true if the event is a timed, non-declined conference within the joinable window.
    func isJoinable(nowMs: Int64) -> Bool {
        hasConference && allDay == nil && treatment != .declined
            && CallWindow.isJoinable(startMs: startMs, endMs: endMs, nowMs: nowMs)
    }
}

extension AppModel {
    /// Loads event details to retrieve the conference link and joins the call.
    func join(_ occurrence: OccurrenceView) async {
        let (id, key) = (occurrence.eventId, occurrence.key)
        let detail = await perform(.joinCall) { try $0.eventDetail(eventId: id, key: key) }
        if let conference = detail?.conference { openCall(conference) }
    }

    /// Target event for the "Join call" action: the selected conference, otherwise the closest
    /// joinable call, or today's next upcoming call.
    var eventToJoin: OccurrenceView? {
        if let selected = selectedOccurrence, selected.hasConference { return selected }
        return Self.eventToJoin(from: todaysOccurrences, nowMs: clock.now().ms)
    }

    static func eventToJoin(from events: [OccurrenceView], nowMs: Int64) -> OccurrenceView? {
        let calls = events.filter {
            $0.hasConference && $0.allDay == nil && $0.treatment != .declined && $0.endMs > nowMs
        }
        let joinable = calls.filter { $0.isJoinable(nowMs: nowMs) }
        return joinable.min { abs($0.startMs - nowMs) < abs($1.startMs - nowMs) }
            ?? calls.min { $0.startMs < $1.startMs }
    }
}

/// Compact button to join an active or upcoming call from an event list.
struct JoinCallButton: View {
    @Environment(AppModel.self) private var model

    let occurrence: OccurrenceView

    var body: some View {
        Button("Join") { Task { await model.join(occurrence) } }
            .buttonStyle(DazeButtonStyle(kind: .primary, size: .small))
            #if os(macOS)
                .help("Join call")
            #endif
    }
}

/// Calls section in General settings.
struct CallSettingsSection: View {
    @Bindable var settings: CallSettings
    #if os(macOS)
        let apps: [InstalledCallApp]
    #endif

    var body: some View {
        Section("Calls") {
            Toggle("Open calls in native apps when installed", isOn: $settings.opensApps)
            #if os(macOS)
                ForEach(apps) { app in
                    let opensApp = settings.opensApp(for: app.id)
                    Toggle(
                        isOn: Binding {
                            settings.opensApp(for: app.id)
                        } set: {
                            settings.setOpensApp($0, for: app.id)
                        }
                    ) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(verbatim: app.service)
                            FormNote(opensApp ? "Opens in \(app.app)" : "Opens in browser")
                        }
                    }
                }
            #endif
        }
    }
}
