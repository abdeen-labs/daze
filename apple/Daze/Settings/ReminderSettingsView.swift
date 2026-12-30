import DazeFFI
import SwiftUI

/// The reminder settings that the engine keeps on this device.
@Observable
final class ReminderSettingsModel {
    /// Nil until the settings have loaded.
    let settings = OptimisticValue<ReminderSettings?>(nil)
    @ObservationIgnored private let commands: SettingsCommands

    init(commands: SettingsCommands) {
        self.commands = commands
    }

    func load() async {
        if let loaded = await commands.performReminders(.loadSettings, { try $0.reminderSettings() }) {
            settings.receive(loaded)
        }
    }

    func setVisible(_ isVisible: Bool, listID: String) async {
        await change {
            for index in $0.lists.indices where $0.lists[index].id == listID {
                $0.lists[index].isVisible = isVisible
            }
        } saving: {
            try $0.setReminderListVisible(listId: listID, isVisible: isVisible)
        }
    }

    func setDefaultList(_ id: String) async {
        await change {
            for index in $0.lists.indices { $0.lists[index].isDefault = $0.lists[index].id == id }
        } saving: {
            try $0.setDefaultReminderList(listId: id)
        }
    }

    func setShowsCompleted(_ shows: Bool) async {
        await change {
            $0.showsCompleted = shows
        } saving: {
            try $0.setShowsCompletedReminders(shows: shows)
        }
    }

    private func change(
        _ edit: (inout ReminderSettings) -> Void,
        saving: @escaping @Sendable (EngineClient.Engine) throws -> Void
    ) async {
        guard var changed = settings.value else { return }
        edit(&changed)
        await settings.change(to: changed) {
            await commands.performReminders(.changeReminderSettings, saving) != nil
        }
    }
}

struct ReminderSettingsView: View {
    @Environment(AppModel.self) private var model
    @State private var settings: ReminderSettingsModel

    init(commands: SettingsCommands) {
        settings = ReminderSettingsModel(commands: commands)
    }

    var body: some View {
        Group {
            if model.reminders.isConnected {
                if let current = settings.settings.value { form(current) } else { Color.clear }
            } else {
                RemindersStatusView(connection: model.reminders.connection)
            }
        }
        .task(id: model.reminders.revision) { await settings.load() }
        // Access can change in System Settings, and this window may be the only one open.
        .task {
            for await _ in NotificationCenter.default.notifications(named: Self.appBecameActive)
                .map({ _ in })
            {
                await model.reminders.connection.recheck()
            }
        }
    }

    private func form(_ current: ReminderSettings) -> some View {
        Form {
            if current.lists.isEmpty {
                Section { Text("There are no reminder lists on this device.") }
            }
            ForEach(ReminderListGroup.groups(of: current.lists)) { group in
                Section(group.title.isEmpty ? String(localized: "Lists") : group.title) {
                    ForEach(group.lists, id: \.id) { list in
                        Toggle(
                            isOn: Binding {
                                list.isVisible
                            } set: { isOn in
                                Task { await settings.setVisible(isOn, listID: list.id) }
                            }
                        ) {
                            HStack(spacing: Theme.Space.m) {
                                CalendarDot(hex: list.color, isHollow: !list.isVisible)
                                Text(list.title)
                            }
                        }
                    }
                }
            }
            Section("Options") {
                defaultList(current.lists.filter(\.canEdit))
                Toggle(
                    "Show completed reminders",
                    isOn: Binding {
                        current.showsCompleted
                    } set: { isOn in
                        Task { await settings.setShowsCompleted(isOn) }
                    })
            }
            Section {
                FormNote("Alerts for reminders come from the Reminders app.")
            }
        }
        .formStyle(.daze)
    }

    @ViewBuilder private func defaultList(_ lists: [ReminderListView]) -> some View {
        if !lists.isEmpty {
            let current = lists.first(where: \.isDefault)
            FormPicker(
                "List for new reminders",
                selection: Binding {
                    current?.id
                } set: { id in
                    if let id { Task { await settings.setDefaultList(id) } }
                },
                current: current.map { Text($0.title) } ?? Text("None"), hex: current?.color
            ) {
                ForEach(lists, id: \.id) { list in
                    HStack(spacing: Theme.Space.m) {
                        CalendarDot(hex: list.color)
                        Text(list.title)
                    }
                    .tag(String?.some(list.id))
                }
            }
        }
    }

    private static var appBecameActive: Notification.Name {
        #if os(macOS)
            NSApplication.didBecomeActiveNotification
        #else
            UIApplication.didBecomeActiveNotification
        #endif
    }
}

/// Offers to connect reminders, or says why that isn't possible.
private struct RemindersStatusView: View {
    @Environment(\.openURL) private var openURL

    let connection: RemindersConnection

    var body: some View {
        switch connection.state {
        case .connected:
            EmptyView()
        case .notAsked:
            EmptyPage(
                "Reminders in your calendar", icon: .done,
                message: Text("See what is due next to your events, and check it off in Daze or in the Reminders app.")
            ) {
                Button("Connect reminders") { Task { await connection.connect() } }
                    .buttonStyle(.dazePrimary)
                    .disabled(connection.isAsking)
            }
        case .denied:
            EmptyPage(
                "Daze can’t read your reminders", icon: .done,
                message: Text("You can allow access under Privacy & Security.")
            ) {
                Button("Open privacy settings") {
                    if let url = Self.privacySettings { openURL(url) }
                }
                .buttonStyle(.dazePrimary)
            }
        case .restricted:
            EmptyPage(
                "Reminders are restricted", icon: .done,
                message: Text("This device doesn’t allow apps to use reminders."))
        case .unavailable:
            EmptyPage("Reminders aren’t available", icon: .done)
        }
    }

    /// The reminders page of the privacy settings on macOS, or Daze's own page on iOS.
    private static var privacySettings: URL? {
        #if os(macOS)
            URL(
                string:
                    "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Reminders"
            )
        #else
            URL(string: UIApplication.openSettingsURLString)
        #endif
    }
}
