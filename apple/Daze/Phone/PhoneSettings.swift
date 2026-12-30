#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// iOS settings navigation stack presented in a sheet.
    struct PhoneSettings: View {
        @Environment(\.dismiss) private var dismiss
        @State private var commands: SettingsCommands
        @State private var path: [SettingsDestination] = []

        let model: AppModel

        init(model: AppModel) {
            self.model = model
            commands = SettingsCommands(engine: model.engine)
        }

        var body: some View {
            @Bindable var commands = commands
            NavigationStack(path: $path) {
                VStack(spacing: 0) {
                    PhoneTitle(title: "Settings", close: { dismiss() })
                    ScrollView {
                        VStack(spacing: Theme.Space.xs) {
                            link("General", .settings, .general)
                            link("Appearance", .palette, .appearance)
                            link("Calendars", .calendar, .calendars(id: nil))
                            link("Reminders", .done, .reminders)
                            link(
                                "Accounts", .person, .accounts(id: nil),
                                count: model.google.problems.count)
                            link("Alerts", .bell, .alerts)
                            link("Mirroring", .copy, .mirroring)
                            link(
                                "Sync", .devices, .sync, count: model.sync.state.attention.count)
                        }
                        .padding(.horizontal, Theme.Phone.margin)
                        .padding(.vertical, Theme.Space.l)
                    }
                }
                .phonePage()
                .phoneSettingsPages(commands: commands, path: $path)
            }
            .question({ Text($0.title) }, presenting: $commands.notice) { _ in
                CommandButton("OK") {}
            } message: {
                Text($0.message)
            }
            // Surface app-level error notices while the settings sheet covers the root view.
            .noticeCard(model, isEnabled: commands.notice == nil)
            .floatingHost()
            .presentationBackground(.dazeWindow)
        }

        private func link(
            _ title: LocalizedStringKey, _ icon: DazeIcon, _ destination: SettingsDestination,
            count: Int = 0
        ) -> some View {
            NavigationLink(value: destination) {
                LinkLine {
                    Icon(icon, size: 21).frame(width: 30)
                    Text(title).font(Theme.Typeface.text(14, .semibold))
                    if count > 0 { CountPill(count: count) }
                }
                .frame(minHeight: 50)
            }
            .buttonStyle(.plain)
        }
    }

    nonisolated extension SettingsDestination {
        /// NavigationStack path required to reach this destination; `.addCalendar` opens as a modal
        /// sheet instead.
        var phonePath: [SettingsDestination] {
            switch self {
            case .general, .appearance, .alerts, .mirroring, .sync, .reminders,
                .calendars(id: nil), .accounts(id: nil):
                [self]
            case .calendars: [.calendars(id: nil), self]
            case .accounts, .iCloudAccount, .problems: [.accounts(id: nil), self]
            case .addCalendar: []
            }
        }
    }

    extension View {
        /// Applies Daze background styling, hides the system navigation bar, and restores swipe-back.
        fileprivate func phonePage() -> some View {
            frame(maxWidth: .infinity, maxHeight: .infinity)
                .background { Rectangle().fill(.dazeWindow).ignoresSafeArea() }
                .toolbarVisibility(.hidden, for: .navigationBar)
                .background { SwipeBack() }
        }

        fileprivate func settingsTitle(_ title: LocalizedStringKey) -> some View {
            modifier(SettingsTitle(title: title))
        }

        /// Registers settings navigation destinations and handles deep-link routing.
        fileprivate func phoneSettingsPages(
            commands: SettingsCommands, path: Binding<[SettingsDestination]>
        ) -> some View {
            modifier(PhoneSettingsPages(commands: commands, path: path))
        }
    }

    private struct SettingsTitle: ViewModifier {
        @Environment(\.dismiss) private var dismiss

        let title: LocalizedStringKey

        func body(content: Content) -> some View {
            VStack(spacing: 0) {
                PhoneTitle(title: title, back: { dismiss() }).padding(.bottom, Theme.Space.m)
                content.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            }
            .phonePage()
        }
    }

    /// Re-enables the interactive edge-swipe back gesture disabled when hiding the system
    /// navigation bar.
    private struct SwipeBack: UIViewControllerRepresentable {
        func makeUIViewController(context: Context) -> Controller { Controller() }
        func updateUIViewController(_ controller: Controller, context: Context) {}

        final class Controller: UIViewController, UIGestureRecognizerDelegate {
            override func viewDidAppear(_ animated: Bool) {
                super.viewDidAppear(animated)
                navigationController?.interactivePopGestureRecognizer?.delegate = self
            }

            func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
                (navigationController?.viewControllers.count ?? 0) > 1
            }
        }
    }

    private struct PhoneSettingsPages: ViewModifier {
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
                // Consume deep-link destinations set by shared cross-platform views.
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
            case .appearance:
                AppearanceSettingsView(settings: model.appearance)
                    .settingsTitle("Appearance")
            case .calendars(id: nil):
                PhoneCalendarList(commands: commands)
            case .calendars(let id?):
                if let calendar = model.calendar(id: id) {
                    PhoneCalendarPage(calendar: calendar, commands: commands)
                } else {
                    // Deleted locally or remotely.
                    EmptyPage("Calendar deleted", icon: .calendar)
                        .settingsTitle("Calendar")
                }
            case .accounts(id: nil):
                PhoneAccountList()
            case .accounts(let id?):
                if let account = model.google.account(id: id) {
                    VStack(spacing: 0) {
                        SignInBanner(google: model.google)
                        AccountDetailView(account: account, commands: commands)
                    }
                    .settingsTitle("Google account")
                } else {
                    EmptyPage("Signed out", icon: .person)
                        .settingsTitle("Google account")
                }
            case .iCloudAccount:
                ICloudAccountView(connection: model.iCloud, commands: commands)
                    .settingsTitle("iCloud")
            case .problems:
                ProblemsView(commands: commands)
                    .settingsTitle("Sync issues")
            case .alerts:
                AlertSettingsView(commands: commands)
                    .settingsTitle("Alerts")
            case .mirroring:
                MirroringSettingsView(commands: commands)
                    .settingsTitle("Mirroring")
            case .sync:
                SyncSettingsView(commands: commands)
                    .settingsTitle("Sync")
            case .reminders:
                ReminderSettingsView(commands: commands)
                    .settingsTitle("Reminders")
            case .addCalendar:
                EmptyView()
            }
        }
    }

    /// Muted section header for iOS settings lists.
    private struct PhoneHeading: View {
        let title: String

        var body: some View {
            Text(title)
                .font(Theme.Typeface.note)
                .foregroundStyle(.dazeMuted)
                .accessibilityAddTraits(.isHeader)
                .padding(.top, Theme.Space.xl)
                .padding(.bottom, Theme.Space.xs)
        }
    }

    // MARK: - Calendars

    private struct PhoneCalendarList: View {
        @Environment(AppModel.self) private var model
        @State private var list: CalendarListModel?

        let commands: SettingsCommands

        var body: some View {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if let list {
                        ForEach(list.groups(of: model.calendars)) { group in
                            PhoneHeading(title: group.title)
                            rows(of: group, in: list)
                        }
                    }
                    VStack(alignment: .leading, spacing: Theme.Space.l) {
                        FormNote(
                            model.calendars.isEmpty
                                ? "Create a local calendar or subscribe to a URL."
                                : "Hold and drag to reorder.")
                        Button("Add calendar", icon: .plus) {
                            model.settingsDestination = .addCalendar
                        }
                        ICloudStatusView(connection: model.iCloud)
                    }
                    .buttonStyle(.dazeSecondary)
                    .padding(.vertical, Theme.Space.xl)
                }
                .padding(.horizontal, Theme.Phone.margin)
                .frame(maxWidth: .infinity, alignment: .leading)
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

        private func rows(of group: CalendarGroup, in list: CalendarListModel) -> some View {
            let ids = group.calendars.map(\.id)
            return VStack(spacing: 0) {
                ForEach(group.calendars, id: \.id) { calendar in
                    NavigationLink(value: SettingsDestination.calendars(id: calendar.id)) {
                        LinkLine {
                            CalendarDot(
                                hex: calendar.color, size: 14, isHollow: !calendar.visible)
                            Text(calendar.name)
                            if CalendarProblem.message(for: calendar, in: model) != nil {
                                Icon(.warning, size: 18)
                                    .foregroundStyle(.dazeDanger)
                                    .accessibilityLabel("Couldn’t be refreshed")
                            }
                        }
                        .frame(minHeight: Theme.Control.fieldHeight)
                    }
                    .buttonStyle(.plain)
                    .accessibilityActions {
                        ForEach([-1, 1], id: \.self) { offset in
                            if let order = ListOrder.moving(calendar.id, by: offset, in: ids) {
                                Button(offset < 0 ? "Move up" : "Move down") {
                                    Task { await list.reorder(order) }
                                }
                            }
                        }
                    }
                }
                .reorderable()
            }
            .reorderContainer(for: CalendarView.self, itemID: \.id) { difference in
                let order = ListOrder.moving(
                    difference.sources, before: difference.next, in: ids)
                Task { await list.reorder(order) }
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
                // Key by calendar ID so per-calendar editing state resets cleanly.
                .id(calendar.id)
                .settingsTitle("Calendar")
                .question(
                    { Text(DeleteWording.title(for: $0, removal: removal)) },
                    presenting: Binding {
                        asksToDelete ? calendar : nil
                    } set: {
                        asksToDelete = $0 != nil
                    }
                ) { _ in
                    CommandButton(DeleteWording.button(removal: removal), role: .destructive, action: delete)
                    CommandButton("Cancel", role: .cancel) {}
                } message: {
                    Text(DeleteWording.message(for: $0, removal: removal))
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
            let iCloud = model.iCloud
            ScrollView {
                if google.accounts.isEmpty, !iCloud.isAccountListed {
                    FirstAccountView(google: google, iCloud: iCloud, connectICloud: connectICloud)
                } else {
                    VStack(alignment: .leading, spacing: 0) {
                        SignInBanner(google: google)
                        if !google.problems.isEmpty {
                            link(.problems) {
                                Text("Sync issues")
                                CountPill(count: google.problems.count)
                            }
                        }
                        if iCloud.isAccountListed {
                            PhoneHeading(title: String(localized: "Apple"))
                            link(.iCloudAccount) { ICloudAccountRow(connection: iCloud) }
                        }
                        if !google.accounts.isEmpty {
                            PhoneHeading(title: String(localized: "Google"))
                            ForEach(google.accounts, id: \.id) { account in
                                link(.accounts(id: account.id)) {
                                    AccountListRow(
                                        name: account.displayName, state: google.state(of: account))
                                }
                            }
                        }
                        AddAccountButton(
                            google: google, iCloud: iCloud, connectICloud: connectICloud
                        )
                        .padding(.vertical, Theme.Space.xl)
                    }
                    .padding(.horizontal, Theme.Phone.margin)
                }
            }
            .settingsTitle("Accounts")
            .recheckingICloud(iCloud)
        }

        private func connectICloud() {
            Task {
                await model.iCloud.connect()
                model.settingsDestination = .iCloudAccount
            }
        }

        private func link(
            _ destination: SettingsDestination, @ViewBuilder label: () -> some View
        ) -> some View {
            NavigationLink(value: destination) {
                LinkLine { label() }.frame(minHeight: Theme.Control.fieldHeight)
            }
            .buttonStyle(.plain)
        }
    }
#endif
