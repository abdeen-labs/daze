#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// The settings: a list of pages, in a sheet of their own.
    struct PhoneSettings: View {
        @Environment(\.dismiss) private var dismiss
        @Environment(\.dynamicTypeSize) private var typeSize
        @State private var commands: SettingsCommands
        @State private var path: [SettingsDestination] = []

        let model: AppModel

        init(model: AppModel) {
            self.model = model
            commands = SettingsCommands(engine: model.engine)
        }

        var body: some View {
            NavigationStack(path: $path) {
                List {
                    link("General", "gearshape", .general)
                    link("Calendars", "calendar", .calendars(id: nil))
                    link(
                        "Accounts", "person.crop.circle", .accounts(id: nil),
                        count: model.google.problems.count)
                    link("Alerts", "bell", .alerts)
                    link(
                        "Sync", "arrow.triangle.2.circlepath", .sync,
                        count: model.sync.state.attention.count)
                }
                .navigationTitle("Settings")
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

        private func link(
            _ title: LocalizedStringKey, _ systemImage: String, _ destination: SettingsDestination,
            count: Int = 0
        ) -> some View {
            NavigationLink(value: destination) {
                HStack {
                    if typeSize.isAccessibilitySize {
                        Text(title)
                    } else {
                        Label(title, systemImage: systemImage)
                    }
                    Spacer(minLength: 0)
                    if count > 0 { CountPill(count: count) }
                }
            }
        }
    }

    nonisolated extension SettingsDestination {
        /// The pages to go through to reach this one, itself last. Adding a calendar is a
        /// sheet over whatever is open.
        var phonePath: [SettingsDestination] {
            switch self {
            case .general, .alerts, .sync, .calendars(id: nil), .accounts(id: nil): [self]
            case .calendars: [.calendars(id: nil), self]
            case .accounts, .problems: [.accounts(id: nil), self]
            case .addCalendar: []
            }
        }
    }

    extension View {
        /// The pages a settings stack can show, and the sheet that adds a calendar.
        func settingsPages(
            commands: SettingsCommands, path: Binding<[SettingsDestination]>
        ) -> some View {
            modifier(SettingsPages(commands: commands, path: path))
        }

        /// Failures of the commands on these pages, and of the app while they cover it.
        func settingsNotices(_ commands: SettingsCommands, _ model: AppModel) -> some View {
            modifier(SettingsNotices(commands: commands, model: model))
        }
    }

    private struct SettingsNotices: ViewModifier {
        @Bindable var commands: SettingsCommands
        let model: AppModel

        func body(content: Content) -> some View {
            content
                .alert(commands.notice?.title ?? "", item: $commands.notice) { _ in
                    Button("OK") {}
                } message: { notice in
                    Text(notice.message)
                }
                .background { Color.clear.noticeAlert(model, isEnabled: commands.notice == nil) }
        }
    }

    private struct SettingsPages: ViewModifier {
        @Environment(AppModel.self) private var model
        @State private var isAdding = false

        let commands: SettingsCommands
        @Binding var path: [SettingsDestination]

        func body(content: Content) -> some View {
            content
                .navigationDestination(for: SettingsDestination.self) { page($0) }
                .sheet(isPresented: $isAdding) {
                    AddCalendarSheet(
                        model: AddCalendarModel(
                            engine: model.engine, usedColors: model.calendars.map(\.color),
                            offersICloud: model.iCloud.state == .connected),
                        onFinish: { _ in })
                }
                // The views shared with the Mac ask for a page this way.
                .onChange(of: model.settingsDestination, initial: true) { _, destination in
                    guard destination != .general else { return }
                    if destination == .addCalendar {
                        isAdding = true
                    } else {
                        path = destination.phonePath
                    }
                    model.settingsDestination = .general
                }
        }

        @ViewBuilder private func page(_ destination: SettingsDestination) -> some View {
            switch destination {
            case .general:
                GeneralSettingsView(commands: commands)
                    .settingsTitle("General")
            case .calendars(id: nil):
                PhoneCalendarList(commands: commands)
            case .calendars(let id?):
                if let calendar = model.calendar(id: id) {
                    PhoneCalendarPage(calendar: calendar, commands: commands)
                } else {
                    // Deleted, here or on Google.
                    ContentUnavailableView("This Calendar Is Gone", systemImage: "calendar")
                }
            case .accounts(id: nil):
                PhoneAccountList()
            case .accounts(let id?):
                if let account = model.google.account(id: id) {
                    AccountDetailView(account: account, commands: commands)
                        .safeAreaInset(edge: .top) { SignInBanner(google: model.google) }
                        .settingsTitle("Google Account")
                } else {
                    ContentUnavailableView("Signed Out", systemImage: "person.crop.circle")
                }
            case .problems:
                ProblemsView(commands: commands)
                    .settingsTitle("Needs You")
            case .alerts:
                AlertSettingsView(commands: commands)
                    .settingsTitle("Alerts")
            case .sync:
                SyncSettingsView(commands: commands)
                    .settingsTitle("Sync")
            case .addCalendar:
                EmptyView()
            }
        }
    }

    extension View {
        fileprivate func settingsTitle(_ title: LocalizedStringKey) -> some View {
            navigationTitle(title).navigationBarTitleDisplayMode(.inline)
        }
    }

    // MARK: - Calendars

    private struct PhoneCalendarList: View {
        @Environment(AppModel.self) private var model
        @State private var list: CalendarListModel?

        let commands: SettingsCommands

        var body: some View {
            List {
                if let list {
                    ForEach(list.groups(of: model.calendars)) { group in
                        Section(group.title) {
                            ForEach(group.calendars, id: \.id) { calendar in
                                NavigationLink(value: SettingsDestination.calendars(id: calendar.id)) {
                                    row(calendar)
                                }
                            }
                            .onMove { source, destination in
                                var ids = group.calendars.map(\.id)
                                ids.move(fromOffsets: source, toOffset: destination)
                                Task { await list.reorder(ids) }
                            }
                        }
                    }
                }
                Section {
                    Button("Add Calendar…") { model.settingsDestination = .addCalendar }
                    ICloudStatusView(connection: model.iCloud)
                } footer: {
                    if model.calendars.isEmpty {
                        Text("Create a calendar on this iPhone, or subscribe to one with its link.")
                    } else {
                        Text("Touch and hold a calendar to change the order.")
                    }
                }
            }
            .settingsTitle("Calendars")
            .onChange(of: model.calendars.map(\.id), initial: true) { _, ids in
                if let list {
                    list.order.receive(ids)
                } else {
                    list = CalendarListModel(calendars: model.calendars, commands: commands)
                }
            }
        }

        private func row(_ calendar: CalendarView) -> some View {
            HStack(spacing: Theme.Space.m) {
                CalendarMark(hex: calendar.color)
                Text(calendar.name)
                Spacer(minLength: 0)
                if PhoneCalendarProblem.message(for: calendar, in: model) != nil {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(.yellow)
                        .accessibilityLabel("Couldn’t be refreshed")
                }
            }
        }
    }

    private struct PhoneCalendarPage: View {
        @Environment(AppModel.self) private var model
        @Environment(\.dismiss) private var dismiss
        @State private var asksToDelete = false

        let calendar: CalendarView
        let commands: SettingsCommands

        var body: some View {
            let removal = model.google.rights(to: calendar).removal
            CalendarDetailView(calendar: calendar, commands: commands) { asksToDelete = true }
                // Each calendar gets its own state, so nothing typed for one can reach another.
                .id(calendar.id)
                .settingsTitle("Calendar")
                .confirmationDialog(
                    DeleteWording.title(for: calendar, removal: removal),
                    isPresented: $asksToDelete, titleVisibility: .visible
                ) {
                    Button(DeleteWording.button(removal: removal), role: .destructive, action: delete)
                } message: {
                    Text(DeleteWording.message(for: calendar, removal: removal))
                }
        }

        private func delete() {
            let id = calendar.id
            Task {
                let deleted: Void? = await commands.perform(.deleteCalendar) {
                    try $0.deleteCalendar(calendarId: id)
                }
                if deleted != nil { dismiss() }
            }
        }
    }

    // MARK: - Accounts

    private struct PhoneAccountList: View {
        @Environment(AppModel.self) private var model

        var body: some View {
            let google = model.google
            Group {
                if google.accounts.isEmpty {
                    ScrollView { ConnectGoogleView(google: google) }
                } else {
                    List {
                        if !google.problems.isEmpty {
                            NavigationLink(value: SettingsDestination.problems) {
                                HStack {
                                    Text("Needs You")
                                    Spacer(minLength: 0)
                                    CountPill(count: google.problems.count)
                                }
                            }
                        }
                        Section("Google") {
                            ForEach(google.accounts, id: \.id) { account in
                                NavigationLink(value: SettingsDestination.accounts(id: account.id)) {
                                    AccountListRow(
                                        name: account.displayName, state: google.state(of: account))
                                }
                            }
                        }
                        Section {
                            Button("Add Google Account…") { google.startSignIn() }
                                .disabled(!google.isConfigured || google.signIn.isUnderWay)
                        } footer: {
                            if !google.isConfigured { Text(SignInWording.notConfigured) }
                        }
                    }
                    .safeAreaInset(edge: .top) { SignInBanner(google: google) }
                }
            }
            .settingsTitle("Accounts")
        }
    }
#endif
