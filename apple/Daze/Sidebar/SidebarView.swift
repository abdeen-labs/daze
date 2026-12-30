#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// The sidebar: a small month for getting around, then every calendar by account.
    struct SidebarView: View {
        @Environment(AppModel.self) private var model

        var body: some View {
            let groups = CalendarGroup.sidebar(calendars: model.calendars, google: model.google)
            List {
                MiniMonthView()
                    .padding(.bottom, 4)
                if let attention = model.sync.state.attention.first {
                    SyncAttentionRow(attention: attention)
                }
                ForEach(groups) { group in
                    Section {
                        ForEach(group.calendars, id: \.id) { calendar in
                            CalendarRow(calendar: calendar)
                        }
                    } header: {
                        SidebarGroupHeader(group: group)
                    }
                }
                if groups.isEmpty, model.phase == .ready {
                    NoCalendarsRow()
                }
            }
            .listStyle(.sidebar)
        }
    }

    private struct NoCalendarsRow: View {
        @Environment(AppModel.self) private var model
        @Environment(\.openSettings) private var openSettings

        var body: some View {
            Section("Calendars") {
                VStack(alignment: .leading, spacing: 8) {
                    Text("No calendars yet.")
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    Button("Add Calendar…") {
                        model.settingsDestination = .addCalendar
                        openSettings()
                    }
                    if model.google.isConfigured {
                        Button("Add Google Account…") {
                            model.settingsDestination = .accounts(id: nil)
                            openSettings()
                        }
                    }
                    ICloudStatusView(connection: model.iCloud)
                }
                .buttonStyle(.dazeSecondary)
            }
        }
    }

    #if DEBUG
        #Preview("Sidebar") {
            SidebarView()
                .sampleModel()
                .frame(width: 230, height: 640)
        }
    #endif
#endif
