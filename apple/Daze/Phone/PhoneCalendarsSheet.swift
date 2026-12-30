#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// Every calendar by account: shown or hidden, with what needs the person.
    struct PhoneCalendarsSheet: View {
        @Environment(\.dismiss) private var dismiss
        @State private var commands: SettingsCommands
        @State private var path: [SettingsDestination] = []

        let model: AppModel

        init(model: AppModel) {
            self.model = model
            commands = SettingsCommands(engine: model.engine)
        }

        var body: some View {
            let groups = CalendarGroup.sidebar(calendars: model.calendars, google: model.google)
            NavigationStack(path: $path) {
                List {
                    ForEach(groups) { group in
                        Section {
                            ForEach(group.calendars, id: \.id) { calendar in
                                PhoneCalendarRow(calendar: calendar) {
                                    path.append(.calendars(id: calendar.id))
                                }
                            }
                            if let account = group.accountID.flatMap(model.google.account(id:)) {
                                AccountAttention(account: account)
                            }
                        } header: {
                            Text(group.title)
                        }
                    }
                    Section {
                        Button("Add Calendar…") { model.settingsDestination = .addCalendar }
                        if model.google.accounts.isEmpty, model.google.isConfigured {
                            NavigationLink("Add Google Account…", value: SettingsDestination.accounts(id: nil))
                                .foregroundStyle(.tint)
                        }
                        ICloudStatusView(connection: model.iCloud)
                    } footer: {
                        if groups.isEmpty {
                            Text("No calendars yet. Create one on this iPhone, or subscribe to one with its link.")
                        }
                    }
                }
                .navigationTitle("Calendars")
                .navigationBarTitleDisplayMode(.inline)
                .keepsBarButtons()
                .toolbar {
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Done") { dismiss() }
                    }
                }
                .settingsPages(commands: commands, path: $path)
            }
            .settingsNotices(commands, model)
        }
    }

    private struct PhoneCalendarRow: View {
        @Environment(AppModel.self) private var model

        let calendar: CalendarView
        let showDetails: () -> Void

        var body: some View {
            HStack(spacing: Theme.Space.m) {
                Toggle(
                    isOn: Binding(
                        get: { calendar.visible },
                        set: { model.setVisible($0, calendarID: calendar.id) })
                ) {
                    VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                        Text(calendar.name)
                        if let error = PhoneCalendarProblem.message(for: calendar, in: model) {
                            Text("Couldn’t refresh: \(error)")
                                .font(.footnote)
                                .foregroundStyle(.dazeAccentInk)
                        }
                    }
                    .frame(maxWidth: .infinity, minHeight: 30, alignment: .leading)
                }
                .toggleStyle(CalendarSwatchToggleStyle(hex: calendar.color))
                Button("About \(calendar.name)", systemImage: "info.circle", action: showDetails)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.borderless)
                    .font(.title3)
            }
            .swipeActions {
                if calendar.source == .link || calendar.source == .google {
                    Button("Refresh", systemImage: "arrow.clockwise") {
                        model.refreshCalendar(id: calendar.id)
                    }
                    .tint(.dazeAccent)
                }
            }
        }
    }

    /// What keeps a calendar from being refreshed. An account that needs its sign-in says so
    /// once, for all of its calendars.
    enum PhoneCalendarProblem {
        static func message(for calendar: CalendarView, in model: AppModel) -> String? {
            if let error = calendar.link?.lastError { return error }
            guard model.google.account(ofCalendar: calendar.id)?.needsSignIn == false else {
                return nil
            }
            return model.google.status(ofCalendar: calendar.id)?.lastError
                .map(GoogleSentence.shown)
        }
    }

    /// The lines under an account that needs the person.
    private struct AccountAttention: View {
        @Environment(AppModel.self) private var model

        let account: AccountView

        var body: some View {
            let state = model.google.state(of: account)
            let problems = model.google.problemCount(ofAccount: account.id)
            if state.needsAttention {
                NavigationLink(value: SettingsDestination.accounts(id: account.id)) {
                    Label { state.wording } icon: {
                        Image(systemName: "exclamationmark.circle").foregroundStyle(.dazeAccentInk)
                    }
                }
            }
            if problems > 0 {
                NavigationLink(value: SettingsDestination.problems) {
                    HStack {
                        Text("Changes that need you")
                        Spacer()
                        CountPill(count: problems)
                    }
                }
            }
        }
    }
#endif
