import SwiftUI

/// Prompts to connect iCloud calendars or explains why they are unavailable. Empty once connected.
struct ICloudStatusView: View {
    @Environment(\.openURL) private var openURL

    let connection: ICloudConnection

    var body: some View {
        content.recheckingICloud(connection)
    }

    @ViewBuilder private var content: some View {
        switch connection.state {
        case .unavailable, .connected:
            EmptyView()
        case .notAsked:
            Button("Connect iCloud calendars") {
                Task { await connection.connect() }
            }
            .disabled(connection.isAsking)
        case .denied:
            VStack(alignment: .leading, spacing: Theme.Space.s) {
                explanation("Daze doesn’t have access to your iCloud calendars.")
                Button("Open privacy settings") {
                    if let url = Self.privacySettings { openURL(url) }
                }
            }
        case .restricted:
            explanation("iCloud calendar access is restricted on this device.")
        case .noAccount:
            explanation("No iCloud calendar account is signed in on this device.")
        }
    }

    private func explanation(_ text: LocalizedStringKey) -> some View {
        Label {
            // Allow wrapping inside the sidebar.
            Text(text)
                .lineLimit(nil)
                .fixedSize(horizontal: false, vertical: true)
        } icon: {
            Icon(.offline, size: 16)
        }
        .foregroundStyle(.dazeMuted)
    }

    /// URL to Calendars privacy settings on macOS, or Daze's settings page on iOS.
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

extension View {
    /// Rechecks calendar access permission whenever the app becomes active (e.g., returning from System Settings).
    func recheckingICloud(_ connection: ICloudConnection) -> some View {
        task {
            #if os(macOS)
                let becameActive = NSApplication.didBecomeActiveNotification
            #else
                let becameActive = UIApplication.didBecomeActiveNotification
            #endif
            for await _ in NotificationCenter.default.notifications(named: becameActive)
                .map({ _ in })
            {
                await connection.recheck()
            }
        }
    }
}
