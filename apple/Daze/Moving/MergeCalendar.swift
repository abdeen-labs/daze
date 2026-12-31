import DazeFFI
import SwiftUI

extension View {
    /// Prompts before deleting or unsubscribing from `calendar`, offering to merge its events
    /// into another calendar.
    func removesCalendar(
        _ calendar: Binding<CalendarView?>, commands: SettingsCommands,
        delete: @escaping (CalendarView) -> Void
    ) -> some View {
        modifier(CalendarRemoval(calendar: calendar, commands: commands, delete: delete))
    }

    /// Presents a card to choose a destination calendar for merging `calendar`.
    func mergesCalendar(_ calendar: Binding<CalendarView?>, commands: SettingsCommands) -> some View
    {
        centerCard(
            isPresented: Binding {
                calendar.wrappedValue != nil
            } set: {
                if !$0 { calendar.wrappedValue = nil }
            }
        ) {
            if let shown = calendar.wrappedValue {
                MergeCard(calendar: shown, commands: commands) { calendar.wrappedValue = nil }
            }
        }
    }
}

private struct CalendarRemoval: ViewModifier {
    @Environment(AppModel.self) private var app
    @State private var merging: CalendarView?

    @Binding var calendar: CalendarView?
    let commands: SettingsCommands
    let delete: (CalendarView) -> Void

    func body(content: Content) -> some View {
        content
            .question(
                { Text(DeleteWording.title(for: $0, removal: removal(of: $0))) },
                presenting: $calendar
            ) { calendar in
                if app.canMerge(calendar) {
                    CommandButton("Move events to another calendar") { merging = calendar }
                }
                CommandButton(
                    DeleteWording.button(removal: removal(of: calendar)), role: .destructive
                ) {
                    delete(calendar)
                }
                CommandButton("Cancel", role: .cancel) {}
            } message: { calendar in
                Text(DeleteWording.message(for: calendar, removal: removal(of: calendar)))
            }
            .mergesCalendar($merging, commands: commands)
    }

    private func removal(of calendar: CalendarView) -> CalendarRights.Removal? {
        app.google.rights(to: calendar).removal
    }
}

private struct MergeCard: View {
    @Environment(AppModel.self) private var app
    @State private var destinations: [CalendarView] = []
    @State private var destinationID: String?

    let calendar: CalendarView
    let commands: SettingsCommands
    let close: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.l) {
            Text("Merge “\(calendar.name)” into another calendar")
                .font(Theme.Typeface.page)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            ChoiceMenu(
                "Merge into", selection: $destinationID,
                current: Text(destination?.name ?? ""), hex: destination?.color
            ) {
                let groups = CalendarGroup.groups(of: destinations)
                ForEach(groups) { group in
                    Section {
                        ForEach(group.calendars, id: \.id) { calendar in
                            HStack(spacing: Theme.Space.m) {
                                CalendarDot(hex: calendar.color)
                                Text(calendar.name)
                            }
                            .tag(Optional(calendar.id))
                        }
                    } header: {
                        if groups.count > 1 { Text(group.title) }
                    }
                }
            }
            .disabled(destinations.isEmpty)
            Text(MoveWording.warning(merging: calendar, into: destination))
                .foregroundStyle(.dazeMuted)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: Theme.Space.s) {
                Spacer()
                Button("Cancel", role: .cancel, action: close)
                    .buttonStyle(.dazeQuiet)
                Button("Merge", action: merge)
                    .buttonStyle(.dazePrimary)
                    .disabled(destination == nil)
            }
        }
        .padding(Theme.Editor.padding)
        .frame(width: 340)
        .background(.dazeCard)
        .onKeyPress(.escape) {
            close()
            return .handled
        }
        .task {
            let id = calendar.id
            let ids = await commands.perform(.mergeCalendar) {
                try $0.mergeDestinations(calendarId: id)
            }
            destinations = app.calendars.filter { ids?.contains($0.id) == true }
            // Prefer a calendar in the same account to preserve events and guests without changes.
            let same = destinations.first(where: calendar.sharesAccount)
            destinationID = (same ?? destinations.first)?.id
        }
    }

    private var destination: CalendarView? {
        destinations.first { $0.id == destinationID }
    }

    private func merge() {
        guard let destinationID else { return }
        close()
        // Progress is displayed on the calendar's settings page.
        Task { await commands.merge(calendar.id, into: destinationID) }
    }
}

/// Displays merge progress or stalled-merge status on a calendar's settings page.
struct MergeSection: View {
    /// Scroll anchor identifier for the top row of the merge section.
    static let place = "merge"

    @Environment(AppModel.self) private var app

    let merge: MergeView
    let commands: SettingsCommands

    var body: some View {
        Section("Merging") {
            if let stuck = merge.stuck {
                SettingsWarning(message: Text(MoveWording.explanation(stuck))).id(Self.place)
                WrappingLine(spacing: Theme.Space.m) {
                    Button("Try again") {
                        Task { await commands.merge(merge.sourceId, into: merge.destinationId) }
                    }
                    Button("Keep calendar", action: stop)
                }
                .buttonStyle(.dazeSecondary)
            } else {
                HStack(spacing: Theme.Space.m) {
                    ProgressView().controlSize(.small).accessibilityHidden(true)
                    Text(MoveWording.progress(merge, into: destination))
                        .fixedSize(horizontal: false, vertical: true)
                }
                .id(Self.place)
                Button("Stop", action: stop).buttonStyle(.dazeSecondary)
            }
        }
    }

    private var destination: String { app.calendar(id: merge.destinationId)?.name ?? "" }

    private func stop() {
        let id = merge.sourceId
        Task { await commands.perform(.mergeCalendar) { try $0.stopMerging(calendarId: id) } }
    }
}

extension SettingsCommands {
    func merge(_ id: String, into destinationID: String) async {
        await performAsync(.mergeCalendar) {
            try await $0.mergeCalendar(calendarId: id, destinationId: destinationID)
        }
    }
}

/// Warning indicator for a calendar whose merge stalled with remaining events.
struct StoppedMergeIcon: View {
    @Environment(AppModel.self) private var app

    let calendar: CalendarView
    let size: CGFloat

    var body: some View {
        if app.merge(of: calendar)?.stuck != nil {
            Icon(.warning, size: size)
                .foregroundStyle(.dazeDanger)
                .help("Some events couldn’t be merged")
                .accessibilityHidden(false)
                .accessibilityLabel("Some events couldn’t be merged")
        }
    }
}

extension AppModel {
    func merge(of calendar: CalendarView) -> MergeView? {
        merges.first { $0.sourceId == calendar.id }
    }

    /// Whether the calendar can be merged into another editable calendar and deleted.
    func canMerge(_ calendar: CalendarView) -> Bool {
        google.rights(to: calendar).removal == .delete && calendar.capabilities.editEvents
            && calendars.contains { $0.id != calendar.id && $0.capabilities.editEvents }
            && !merges.contains { [$0.sourceId, $0.destinationId].contains(calendar.id) }
    }
}
