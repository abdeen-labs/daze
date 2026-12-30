import DazeFFI
import SwiftUI

/// A page of the settings window. Set `AppModel.settingsDestination` and open the window
/// `SettingsView.id` to show one.
nonisolated enum SettingsDestination: Hashable, Sendable {
    case general
    case appearance
    /// The list of calendars, with one of them selected when `id` is set.
    case calendars(id: String?)
    /// The sheet or page that adds a local calendar or subscribes to a link.
    case addCalendar
    /// The accounts, with one of them selected when `id` is set.
    case accounts(id: String?)
    /// The changes that Google didn't take and that wait for a decision.
    case problems
    case alerts
    /// The Daze account that keeps the user's devices in sync.
    case sync
}

/// The pages listed at the side of the settings window.
nonisolated enum SettingsTab: Hashable, Sendable {
    case general, appearance, calendars, accounts, alerts, sync

    var destination: SettingsDestination {
        switch self {
        case .general: .general
        case .appearance: .appearance
        case .calendars: .calendars(id: nil)
        case .accounts: .accounts(id: nil)
        case .alerts: .alerts
        case .sync: .sync
        }
    }
}

nonisolated extension SettingsDestination {
    var tab: SettingsTab {
        switch self {
        case .general: .general
        case .appearance: .appearance
        case .calendars, .addCalendar: .calendars
        case .accounts, .problems: .accounts
        case .alerts: .alerts
        case .sync: .sync
        }
    }
}

#if os(macOS)
    /// The settings window's content.
    ///
    /// `AppModel.settingsDestination` is where the window is, not only where it opens: moving
    /// around in the window writes it back. Setting it from outside then always has an effect,
    /// even if it was set to the same page before.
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
            // The title bar's height comes on top of this.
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
            case .calendars:
                SettingsPage("Calendars") { CalendarSettingsView(commands: commands) }
            case .accounts:
                SettingsPage("Accounts") { AccountsSettingsView(commands: commands) }
            case .alerts:
                SettingsPage("Alerts") { AlertSettingsView(commands: commands) }
            case .sync:
                SettingsPage("Sync") { SyncSettingsView(commands: commands) }
            }
        }
    }

    private struct SettingsSidebar: View {
        @Environment(AppModel.self) private var model

        var body: some View {
            VStack(alignment: .leading, spacing: 2) {
                row("General", .settings, .general)
                row("Appearance", .palette, .appearance)
                row("Calendars", .calendar, .calendars)
                row("Accounts", .person, .accounts, count: model.google.problems.count)
                row("Alerts", .bell, .alerts)
                row("Sync", .devices, .sync, count: model.sync.state.attention.count)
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
