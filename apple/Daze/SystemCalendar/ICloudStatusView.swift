import SwiftUI

/// Offers to connect the iCloud calendars, or says why they aren't there. Shows nothing once
/// they are.
struct ICloudStatusView: View {
    @Environment(\.openURL) private var openURL

    let connection: ICloudConnection

    var body: some View {
        content
            // They may be coming back from System Settings.
            .task {
                for await _ in NotificationCenter.default.notifications(named: Self.appBecameActive)
                    .map({ _ in })
                {
                    await connection.recheck()
                }
            }
    }

    @ViewBuilder private var content: some View {
        switch connection.state {
        case .unavailable, .connected:
            EmptyView()
        case .notAsked:
            Button("Connect iCloud Calendars…") {
                Task { await connection.connect() }
            }
            .disabled(connection.isAsking)
        case .denied:
            VStack(alignment: .leading, spacing: Theme.Space.s) {
                explanation("Daze isn’t allowed to see your iCloud calendars.")
                Button("Open Privacy Settings…") {
                    if let url = Self.privacySettings { openURL(url) }
                }
            }
        case .restricted:
            explanation("This device’s settings don’t let Daze see iCloud calendars.")
        case .noAccount:
            explanation("There’s no iCloud account with calendars on this device.")
        }
    }

    private func explanation(_ text: LocalizedStringKey) -> some View {
        Label {
            // A sidebar would cut a label off after one line.
            Text(text)
                .lineLimit(nil)
                .fixedSize(horizontal: false, vertical: true)
        } icon: {
            Image(systemName: "icloud.slash")
        }
        .foregroundStyle(.secondary)
    }

    private static var appBecameActive: Notification.Name {
        #if os(macOS)
            NSApplication.didBecomeActiveNotification
        #else
            UIApplication.didBecomeActiveNotification
        #endif
    }

    /// The Calendars page of Privacy & Security, or Daze's own page on iPhone.
    static var privacySettings: URL? {
        #if os(macOS)
            URL(
                string:
                    "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Calendars"
            )
        #else
            URL(string: UIApplication.openSettingsURLString)
        #endif
    }
}
