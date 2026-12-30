#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// Whether alerts reach this iPhone, and what is missing if they don't. The only place, with
    /// the end of joining an account, that asks for permission.
    struct PushPermissionSection: View {
        @Environment(AppModel.self) private var model
        @Environment(\.openURL) private var openURL

        /// On the Sync page there is an account, and nothing to say while all is well.
        var isOnSyncPage = false

        var body: some View {
            if let pushes = model.pushes {
                if model.sync.state.phase == .member {
                    if !model.sync.state.isOut { permission(pushes) }
                } else if !isOnSyncPage {
                    Section("Alerts on This iPhone") {
                        TextWithActions {
                            words("Alerts come through your Daze account, so that they arrive while Daze is closed. This iPhone isn’t in one yet.")
                        } actions: {
                            Button("Set Up Sync") { model.settingsDestination = .sync }
                        }
                    }
                }
            }
        }

        @ViewBuilder private func permission(_ pushes: PushedAlerts) -> some View {
            switch pushes.permission {
            case .notAsked:
                section("Daze needs your permission to show alerts on this iPhone.") {
                    Button("Turn On Alerts") { Task { await pushes.askPermission() } }
                }
            case .denied:
                section("Notifications are turned off for Daze, so no alerts come to this iPhone.") {
                    settingsButton
                }
            case .quiet:
                section("Alerts go to Notification Center without a banner.") { settingsButton }
            case .allowed, .unavailable:
                EmptyView()
            }
        }

        private func section(
            _ text: LocalizedStringKey, @ViewBuilder button: () -> some View
        ) -> some View {
            Section("Alerts on This iPhone") {
                TextWithActions { words(text) } actions: { button() }
            }
        }

        private func words(_ text: LocalizedStringKey) -> some View {
            Text(text).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }

        private var settingsButton: some View {
            Button("Open Settings") {
                if let url = URL(string: UIApplication.openNotificationSettingsURLString) {
                    openURL(url)
                }
            }
        }
    }
#endif
