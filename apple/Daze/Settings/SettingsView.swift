import DazeFFI
import SwiftUI

/// A page of the settings window. Set `AppModel.settingsDestination` and open the window
/// `SettingsView.id` to show one.
nonisolated enum SettingsDestination: Hashable, Sendable {
    case general
    case appearance
    #if os(macOS)
        case menuBar
    #endif
    /// Calendars page, optionally selecting the calendar with `id`.
    case calendars(id: String?)
    /// Sheet or page for adding a local or subscribed calendar.
    case addCalendar
    /// Accounts page, optionally selecting the account with `id`.
    case accounts(id: String?)
    /// The iCloud account of this device, on the accounts page.
    case iCloudAccount
    /// Rejected Google sync changes awaiting user resolution.
    case problems
    case alerts
    /// Rules that copy events from one calendar to another.
    case mirroring
    /// Device sync settings.
    case sync
    case reminders
    #if os(macOS)
        /// Assistants that can use the calendars.
        case assistants
    #endif
}

/// Top-level settings sidebar tabs.
nonisolated enum SettingsTab: Hashable, Sendable {
    case general, appearance, calendars, accounts, alerts, mirroring, sync, reminders
    #if os(macOS)
        case menuBar
        case assistants
    #endif

    var destination: SettingsDestination {
        switch self {
        case .general: .general
        case .appearance: .appearance
        #if os(macOS)
            case .menuBar: .menuBar
        #endif
        case .calendars: .calendars(id: nil)
        case .accounts: .accounts(id: nil)
        case .alerts: .alerts
        case .mirroring: .mirroring
        case .sync: .sync
        case .reminders: .reminders
        #if os(macOS)
            case .assistants: .assistants
        #endif
        }
    }
}

nonisolated extension SettingsDestination {
    var tab: SettingsTab {
        switch self {
        case .general: .general
        case .appearance: .appearance
        #if os(macOS)
            case .menuBar: .menuBar
        #endif
        case .calendars, .addCalendar: .calendars
        case .accounts, .iCloudAccount, .problems: .accounts
        case .alerts: .alerts
        case .mirroring: .mirroring
        case .sync: .sync
        case .reminders: .reminders
        #if os(macOS)
            case .assistants: .assistants
        #endif
        }
    }
}

#if os(macOS)
    /// Settings window content.
    ///
    /// Navigation writes back to `AppModel.settingsDestination` so external navigation always
    /// takes effect, even when targeting the previously selected page.
    struct SettingsView: View {
        static let id = "settings"

        @Environment(AppModel.self) private var model

        var body: some View {
            SettingsPages(engine: model.engine, loginItem: LoginItemModel())
        }
    }

    struct SettingsPages: View {
        @Environment(AppModel.self) private var model
        @State private var commands: SettingsCommands
        @State private var loginItem: LoginItemModel

        init(engine: EngineClient, loginItem: LoginItemModel) {
            commands = SettingsCommands(engine: engine)
            self.loginItem = loginItem
        }

        var body: some View {
            @Bindable var commands = commands
            HStack(spacing: 0) {
                SettingsSidebar()
                page
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(.dazeWindow)
            .question({ Text($0.title) }, presenting: $commands.notice) { _ in
                CommandButton("OK") {}
            } message: {
                Text($0.message)
            }
            .floatingHost()
            .ignoresSafeArea()
            // Excludes the window title bar height.
            .frame(width: 880, height: 628)
            .dazeLook(model.appearance)
            // The main window starts the app; settings may open without it.
            .task { await model.start() }
        }

        @ViewBuilder private var page: some View {
            switch model.settingsDestination.tab {
            case .general:
                SettingsPage("General") {
                    GeneralSettingsView(commands: commands, loginItem: loginItem)
                }
            case .appearance:
                SettingsPage("Appearance") { AppearanceSettingsView(settings: model.appearance) }
            case .menuBar:
                SettingsPage("Menu bar") { MenuBarSettingsView(settings: model.menuBar) }
            case .calendars:
                SettingsPage("Calendars") { CalendarSettingsView(commands: commands) }
            case .accounts:
                SettingsPage("Accounts") { AccountsSettingsView(commands: commands) }
            case .alerts:
                SettingsPage("Alerts") { AlertSettingsView(commands: commands) }
            case .mirroring:
                SettingsPage("Mirroring") { MirroringSettingsView(commands: commands) }
            case .sync:
                SettingsPage("Sync") { SyncSettingsView(commands: commands) }
            case .reminders:
                SettingsPage("Reminders") { ReminderSettingsView(commands: commands) }
            case .assistants:
                SettingsPage("Assistants") { AssistantsSettingsView(commands: commands) }
            }
        }
    }

    private struct SettingsSidebar: View {
        @Environment(AppModel.self) private var model

        var body: some View {
            VStack(alignment: .leading, spacing: 2) {
                row("General", .settings, .general)
                row("Appearance", .palette, .appearance)
                row("Menu bar", .menuBar, .menuBar)
                row("Calendars", .calendar, .calendars)
                row("Reminders", .done, .reminders)
                row("Accounts", .person, .accounts, count: model.google.problems.count)
                row("Alerts", .bell, .alerts)
                row("Mirroring", .copy, .mirroring)
                row("Sync", .devices, .sync, count: model.sync.state.attention.count)
                row("Assistants", .robot, .assistants)
            }
            .padding(.horizontal, Theme.Agenda.margin)
            .padding(.top, Theme.Agenda.topSpace)
            .frame(width: 204)
            .frame(maxHeight: .infinity, alignment: .top)
            .background {
                UnevenRoundedRectangle(
                    bottomTrailingRadius: Theme.Radius.window, topTrailingRadius: Theme.Radius.window
                )
                .fill(.dazeToday)
                .movesWindow()
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Settings pages")
        }

        private func row(
            _ title: LocalizedStringKey, _ icon: DazeIcon, _ tab: SettingsTab, count: Int = 0
        ) -> some View {
            let isSelected = model.settingsDestination.tab == tab
            return Button {
                if !isSelected { model.settingsDestination = tab.destination }
            } label: {
                HStack {
                    Label(title, icon: icon)
                    Spacer(minLength: 0)
                    if count > 0 { CountPill(count: count) }
                }
            }
            .buttonStyle(SideRowStyle(isSelected: isSelected, isOnTint: true))
            .accessibilityAddTraits(isSelected ? .isSelected : [])
        }
    }
#endif
