import DazeFFI
import SwiftUI

/// iCloud in the list of accounts.
struct ICloudAccountRow: View {
    let connection: ICloudConnection

    var body: some View {
        HStack(spacing: Theme.Space.s) {
            Text(verbatim: "iCloud")
            Spacer(minLength: 0)
            if connection.state != .connected {
                Icon(.alert, size: 15)
                    .foregroundStyle(.dazeDanger)
                    .help("Not connected")
                    .accessibilityLabel("Not connected")
            }
        }
    }
}

/// The iCloud account on the accounts page: its calendars, or why there are none.
struct ICloudAccountView: View {
    @Environment(\.openURL) private var openURL

    let connection: ICloudConnection
    let commands: SettingsCommands

    var body: some View {
        switch connection.state {
        case .connected:
            ICloudCalendarsForm(commands: commands)
        case .notAsked, .unavailable:
            EmptyPage(
                "iCloud isn’t connected", icon: .calendar,
                message: Text("Connect iCloud to see and edit your calendars in Daze.")
            ) {
                Button("Connect iCloud") { Task { await connection.connect() } }
                    .buttonStyle(.dazePrimary)
                    .disabled(connection.isAsking || connection.state == .unavailable)
            }
        case .denied:
            EmptyPage(
                "Daze can’t see your iCloud calendars", icon: .calendar,
                message: Text("Allow full access to calendars in the privacy settings.")
            ) {
                Button("Open privacy settings") {
                    if let url = ICloudStatusView.privacySettings { openURL(url) }
                }
                .buttonStyle(.dazePrimary)
            }
        case .restricted:
            EmptyPage(
                "iCloud calendars are restricted", icon: .calendar,
                message: Text("This device doesn’t allow apps to use calendars."))
        case .noAccount:
            EmptyPage(
                "No iCloud calendars on \(DeviceWording.thisDevice)", icon: .calendar,
                message: Text("Sign in to iCloud in the system settings and turn on Calendars there."))
        }
    }
}

private struct ICloudCalendarsForm: View {
    @Environment(\.openURL) private var openURL
    @Environment(AppModel.self) private var model
    @State private var isAdding = false

    let commands: SettingsCommands

    var body: some View {
        Form {
            Section {
                VStack(alignment: .leading, spacing: Theme.Space.xs) {
                    Text(verbatim: "iCloud")
                        .font(Theme.Typeface.page)
                        .accessibilityAddTraits(.isHeader)
                    HStack(spacing: Theme.Space.s) {
                        Icon(.done, size: 16).foregroundStyle(.dazeMuted)
                        Text("Connected").foregroundStyle(.dazeMuted)
                    }
                }
            }
            Section("Calendars") {
                ForEach(model.calendars.filter { $0.source == .iCloud }, id: \.id) {
                    AccountCalendarRow(calendar: $0, commands: commands, share: { _ in })
                }
                Button("New calendar", icon: .plus) { isAdding = true }
                    .buttonStyle(.dazeSmall)
            }
            Section {
                TextWithActions {
                    FormNote("To disconnect iCloud, turn off calendar access for Daze.")
                } actions: {
                    Button("Open privacy settings") {
                        if let url = ICloudStatusView.privacySettings { openURL(url) }
                    }
                    .buttonStyle(.dazeSecondary)
                }
            }
        }
        .formStyle(.daze)
        .sheet(isPresented: $isAdding) {
            AddCalendarSheet(
                model: AddCalendarModel(
                    engine: model.engine, usedColors: model.calendars.map(\.color),
                    offersICloud: true, kind: .iCloud),
                onFinish: { _ in })
        }
    }
}
