import DazeFFI
import SwiftUI

extension OccurrenceView {
    /// Whether to offer the call where only calls about to start or under way have a button.
    /// An all-day event has no time to join at.
    func isJoinable(nowMs: Int64) -> Bool {
        hasConference && allDay == nil && treatment != .declined
            && CallWindow.isJoinable(startMs: startMs, endMs: endMs, nowMs: nowMs)
    }
}

extension AppModel {
    /// Opens the event's call. The link is loaded now, since lists only know that there is one.
    func join(_ occurrence: OccurrenceView) async {
        let (id, key) = (occurrence.eventId, occurrence.key)
        let detail = await perform(.joinCall) { try $0.eventDetail(eventId: id, key: key) }
        if let conference = detail?.conference { openCall(conference) }
    }

    /// The event whose call "Join call" opens: the selected one, or else the call closest to
    /// starting among those that can be joined now, or else today's next one.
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

/// Small button for a call that can be joined, in a list of events.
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

/// "Calls" in General settings.
struct CallSettingsSection: View {
    @Bindable var settings: CallSettings
    #if os(macOS)
        let apps: [InstalledCallApp]
    #endif

    var body: some View {
        Section("Calls") {
            Toggle(isOn: $settings.opensApps) {
                LabelWithNote(
                    "Open calls in their app when installed",
                    note: "Calls open in the browser otherwise.")
            }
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
                            FormNote(opensApp ? "Opens in \(app.app)" : "Opens in the browser")
                        }
                    }
                }
            #endif
        }
    }
}
