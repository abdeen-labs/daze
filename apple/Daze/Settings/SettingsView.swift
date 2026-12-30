import SwiftUI

/// A page of the settings window. Set `AppModel.settingsDestination` and call the
/// `openSettings` environment action to show one.
nonisolated enum SettingsDestination: Hashable, Sendable {
    case general
    /// The list of calendars, with one of them selected when `id` is set.
    case calendars(id: String?)
    /// The sheet or page that adds a local calendar or subscribes to a link.
    case addCalendar
    /// The accounts, with one of them selected when `id` is set.
    case accounts(id: String?)
    /// The changes that Google didn't take and that wait for a decision.
    case problems
    case alerts
    /// The Daze account that keeps the person's devices in step.
    case sync
}

/// The settings window's tabs.
nonisolated enum SettingsTab: Hashable, Sendable {
    case general, calendars, accounts, alerts, sync

    var destination: SettingsDestination {
        switch self {
        case .general: .general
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
        @Environment(AppModel.self) private var model

        var body: some View {
            SettingsTabs(engine: model.engine, loginItem: LoginItemModel())
        }
    }

    struct SettingsTabs: View {
        @Environment(AppModel.self) private var model
        @State private var commands: SettingsCommands
        @State private var loginItem: LoginItemModel

        init(engine: EngineClient, loginItem: LoginItemModel) {
            commands = SettingsCommands(engine: engine)
            self.loginItem = loginItem
        }

        var body: some View {
            @Bindable var commands = commands
            TabView(
                selection: Binding(
                    get: { model.settingsDestination.tab },
                    set: { tab in
                        if tab != model.settingsDestination.tab {
                            model.settingsDestination = tab.destination
                        }
                    })
            ) {
                Tab("General", systemImage: "gearshape", value: SettingsTab.general) {
                    GeneralSettingsView(commands: commands, loginItem: loginItem)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Tab("Calendars", systemImage: "calendar", value: SettingsTab.calendars) {
                    CalendarSettingsView(commands: commands)
                        .frame(height: 520)
                }
                Tab("Accounts", systemImage: "person.crop.circle", value: SettingsTab.accounts) {
                    AccountsSettingsView(commands: commands)
                        .frame(height: 560)
                }
                Tab("Alerts", systemImage: "bell", value: SettingsTab.alerts) {
                    AlertSettingsView(commands: commands)
                        .frame(height: 560)
                }
                Tab("Sync", systemImage: "laptopcomputer.and.iphone", value: SettingsTab.sync) {
                    SyncSettingsView(commands: commands)
                        .frame(height: 620)
                }
            }
            .frame(width: 700)
            // The main window starts the app; settings may open without it.
            .task { await model.start() }
            .alert(commands.notice?.title ?? "", item: $commands.notice) { _ in
                Button("OK") {}
            } message: { notice in
                Text(notice.message)
            }
        }
    }
#endif

/// Something in settings that needs attention.
struct SettingsWarning: View {
    let message: Text

    var body: some View {
        Label {
            message.fixedSize(horizontal: false, vertical: true)
        } icon: {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.yellow)
        }
    }
}
