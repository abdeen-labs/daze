#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// Prompts the user to configure Sync or grant notification permission for iPhone alerts.
    struct PushPermissionSection: View {
        @Environment(AppModel.self) private var model
        @Environment(\.openURL) private var openURL

        /// Hides the Sync setup prompt when already displayed on the Sync settings page.
        var isOnSyncPage = false

        var body: some View {
            if let pushes = model.pushes {
                if model.sync.state.phase == .member {
                    if !model.sync.state.isOut { permission(pushes) }
                } else if !isOnSyncPage {
                    Section("Alerts on this iPhone") {
                        TextWithActions {
                            words("Set up Sync to receive alerts when Daze is closed.")
                        } actions: {
                            Button("Set up sync") { model.settingsDestination = .sync }
                                .buttonStyle(.dazeSmall)
                        }
                    }
                }
            }
        }

        @ViewBuilder private func permission(_ pushes: PushedAlerts) -> some View {
            switch pushes.permission {
            case .notAsked:
                section("Allow notifications to receive alerts on this iPhone.") {
                    Button("Turn on alerts") { Task { await pushes.askPermission() } }
                }
            case .denied:
                section("Notifications are turned off in Settings.") {
                    settingsButton
                }
            case .quiet:
                section("Notification banners are turned off.") { settingsButton }
            case .allowed, .unavailable:
                EmptyView()
            }
        }

        private func section(
            _ text: LocalizedStringKey, @ViewBuilder button: () -> some View
        ) -> some View {
            Section("Alerts on this iPhone") {
                TextWithActions { words(text) } actions: { button().buttonStyle(.dazeSmall) }
            }
        }

        private func words(_ text: LocalizedStringKey) -> some View {
            Text(text).foregroundStyle(.dazeMuted).fixedSize(horizontal: false, vertical: true)
        }

        private var settingsButton: some View {
            Button("Open settings") {
                if let url = URL(string: UIApplication.openNotificationSettingsURLString) {
                    openURL(url)
                }
            }
        }
    }
#endif
