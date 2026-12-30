import DazeFFI
import SwiftUI

/// Details and calendars for a single Google account.
struct AccountDetailView: View {
    fileprivate enum Sheet: Identifiable {
        case signOut, newCalendar
        case sharing(CalendarView)

        var id: String {
            switch self {
            case .signOut: "sign-out"
            case .newCalendar: "new-calendar"
            case .sharing(let calendar): "sharing/\(calendar.id)"
            }
        }
    }

    @Environment(AppModel.self) private var model
    @State private var sheet: Sheet?

    let account: AccountView
    let commands: SettingsCommands

    var body: some View {
        let google = model.google
        let calendars = model.calendars.filter {
            google.status(ofCalendar: $0.id)?.accountId == account.id
        }
        let hidden = calendars.filter { google.status(ofCalendar: $0.id)?.isHidden == true }
        Form {
            AccountStateSection(account: account, google: google)
            if !account.needsSignIn {
                WithheldPermissionsSection(account: account, google: google)
            }
            Section("Calendars") {
                ForEach(calendars.filter { calendar in !hidden.contains { $0.id == calendar.id } }, id: \.id) {
                    AccountCalendarRow(
                        calendar: $0, commands: commands, share: { sheet = .sharing($0) })
                }
                if account.canManageCalendars, !account.needsSignIn {
                    Button("New calendar", icon: .plus) { sheet = .newCalendar }
                        .buttonStyle(.dazeSmall)
                }
            }
            if !hidden.isEmpty {
                Section {
                    ForEach(hidden, id: \.id) {
                        AccountCalendarRow(
                            calendar: $0, commands: commands, share: { sheet = .sharing($0) })
                    }
                } header: {
                    Text("Hidden on Google")
                } footer: {
                    Text("Hidden calendars don’t sync. Enable one to restore it in Daze and Google.")
                }
            }
            Section {
                Button("Sign out", role: .destructive) { sheet = .signOut }
                    .buttonStyle(.dazeSecondary)
            }
        }
        .formStyle(.daze)
        .sheet(item: $sheet) { sheet in
            Group {
                switch sheet {
                case .signOut: SignOutSheet(account: account, commands: commands)
                case .newCalendar:
                    NewGoogleCalendarSheet(
                        accountID: account.id, usedColors: model.calendars.map(\.color),
                        commands: commands)
                case .sharing(let calendar):
                    SharingSheet(
                        calendar: calendar, account: google.account(id: account.id),
                        google: google, engine: model.engine)
                }
            }
            .dazeSheet()
        }
    }
}

private struct AccountStateSection: View {
    let account: AccountView
    let google: GoogleAccounts

    var body: some View {
        let state = google.state(of: account)
        let problems = google.problemCount(ofAccount: account.id)
        Section {
            TextWithActions {
                VStack(alignment: .leading, spacing: Theme.Space.xs) {
                    Text(account.displayName)
                        .font(Theme.Typeface.page)
                        .textSelection(.enabled)
                        .accessibilityAddTraits(.isHeader)
                    HStack(spacing: Theme.Space.s) {
                        if state == .syncing {
                            ProgressView().controlSize(.mini).accessibilityHidden(true)
                        } else {
                            Icon(state.needsAttention ? .alert : .done, size: 16)
                                .foregroundStyle(state.needsAttention ? .dazeDanger : .dazeMuted)
                        }
                        state.wording
                            .foregroundStyle(.dazeMuted)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            } actions: {
                if state == .needsSignIn {
                    Button("Sign in again") { google.startSignIn(accountID: account.id) }
                        .buttonStyle(.dazePrimary)
                        .disabled(!google.isConfigured || google.signIn.isUnderWay)
                } else {
                    Button("Sync now") { Task { await google.sync(accountID: account.id) } }
                        .buttonStyle(.dazeSecondary)
                        .disabled(state == .syncing)
                }
            }
            if problems > 0 { ProblemsLink(count: problems) }
            if account.unsentChanges > 0 {
                let count = Int(account.unsentChanges)
                Text(
                    account.needsSignIn
                        ? (count == 1
                            ? "1 pending change (sign in to sync)"
                            : "\(count) pending changes (sign in to sync)")
                        : (count == 1
                            ? "1 pending change"
                            : "\(count) pending changes")
                )
                .foregroundStyle(.dazeMuted)
            }
        }
    }
}

private struct ProblemsLink: View {
    @Environment(AppModel.self) private var model

    let count: Int

    var body: some View {
        #if os(macOS)
            Button {
                model.settingsDestination = .problems
            } label: {
                LinkLine {
                    Text("Sync issues")
                    CountPill(count: count)
                }
            }
            .buttonStyle(.plain)
        #else
            NavigationLink(value: SettingsDestination.problems) {
                LinkLine {
                    Text("Sync issues")
                    CountPill(count: count)
                }
            }
            .buttonStyle(.plain)
        #endif
    }
}

/// Permissions not granted when the user signed in.
private struct WithheldPermissionsSection: View {
    let account: AccountView
    let google: GoogleAccounts

    var body: some View {
        if !account.canManageCalendars || !account.canShare {
            Section("Missing permissions") {
                if !account.canManageCalendars {
                    Label(
                        "Create, rename, and delete calendars",
                        icon: .alert)
                }
                if !account.canShare {
                    Label("Manage calendar sharing", icon: .people)
                }
                TextWithActions {
                    Text("Sign in again to grant these permissions.")
                        .foregroundStyle(.dazeMuted)
                } actions: {
                    Button("Allow in browser") { google.startSignIn(accountID: account.id) }
                        .buttonStyle(.dazeSecondary)
                        .disabled(!google.isConfigured || google.signIn.isUnderWay)
                }
            }
        }
    }
}

// MARK: - Calendars

#if os(macOS)
    /// Row for a calendar of an account with a visibility toggle and action menu.
    struct AccountCalendarRow: View {
        @Environment(AppModel.self) private var app
        @State private var model: CalendarDetailModel
        @State private var isRenaming = false
        @State private var isColoring = false
        @State private var asksToRemove = false

        let calendar: CalendarView
        let commands: SettingsCommands
        let share: (CalendarView) -> Void

        init(
            calendar: CalendarView, commands: SettingsCommands,
            share: @escaping (CalendarView) -> Void
        ) {
            self.calendar = calendar
            self.commands = commands
            self.share = share
            model = CalendarDetailModel(calendar: calendar, commands: commands)
        }

        var body: some View {
            let shown = model.calendar.value
            let status = app.google.status(ofCalendar: calendar.id)
            let rights = app.google.rights(to: calendar)
            HStack(spacing: Theme.Space.m) {
                CalendarDot(hex: shown.color, isHollow: !shown.visible)
                CalendarRowLabel(name: shown.name, status: status)
                Spacer(minLength: 0)
                ActionMenu(style: .dazeSmallIcon) {
                    Label("Options for \(shown.name)", icon: .more)
                } rows: {
                    if rights.canRename { CommandButton("Rename") { isRenaming = true } }
                    if rights.canRecolor { CommandButton("Change color") { isColoring = true } }
                    if rights.sharing != .unavailable {
                        CommandButton("Sharing") { share(shown) }
                    }
                    CommandButton("Alerts") { app.settingsDestination = .calendars(id: calendar.id) }
                    if let removal = rights.removal {
                        MenuLine()
                        CommandButton(removal == .delete ? "Delete" : "Unsubscribe", role: .destructive) {
                            asksToRemove = true
                        }
                    }
                }
                .floating(isPresented: $isColoring, edge: .trailing) {
                    VStack(alignment: .leading, spacing: Theme.Space.m) {
                        CalendarColorPicker(hex: shown.color) { hex in
                            Task { await model.setColor(hex) }
                        }
                        if let note = ColorWording.note(for: shown.source) { FormNote(Text(note)) }
                    }
                    .padding(Theme.Space.l)
                    .background(.dazeCard)
                }
                Toggle(
                    "Show \(shown.name)",
                    isOn: Binding(
                        get: { shown.visible },
                        set: { visible in Task { await model.setVisible(visible) } })
                )
                .toggleStyle(.dazeBareSwitch)
                .help(shown.visible ? "Hide this calendar" : "Show this calendar")
            }
            .onChange(of: calendar) { model.receive(calendar) }
            .renameCard(
                "Rename calendar", isPresented: $isRenaming, name: $model.nameDraft,
                note: calendar.source != .google || status?.role == .owner
                    ? nil : Text("Only changes the name for your account."),
                cancel: { model.nameDraft = shown.name }
            ) {
                Task { await model.commitName() }
            }
            .question(
                { (_: CalendarView) in
                    Text(DeleteWording.title(for: shown, removal: rights.removal))
                },
                presenting: Binding(
                    get: { asksToRemove ? shown : nil }, set: { asksToRemove = $0 != nil })
            ) { _ in
                CommandButton(DeleteWording.button(removal: rights.removal), role: .destructive) {
                    let id = calendar.id
                    Task {
                        await commands.perform(.deleteCalendar) {
                            try $0.deleteCalendar(calendarId: id)
                        }
                    }
                }
                CommandButton("Cancel", role: .cancel) {}
            } message: { _ in
                Text(DeleteWording.message(for: shown, removal: rights.removal))
            }
        }
    }
#endif

#if os(iOS)
    /// Row linking to a calendar's detail settings.
    struct AccountCalendarRow: View {
        @Environment(AppModel.self) private var app

        let calendar: CalendarView
        let commands: SettingsCommands
        let share: (CalendarView) -> Void

        var body: some View {
            NavigationLink(value: SettingsDestination.calendars(id: calendar.id)) {
                LinkLine {
                    CalendarDot(hex: calendar.color, isHollow: !calendar.visible)
                    CalendarRowLabel(
                        name: calendar.name, status: app.google.status(ofCalendar: calendar.id))
                }
            }
            .buttonStyle(.plain)
        }
    }
#endif

private struct CalendarRowLabel: View {
    let name: String
    let status: SyncStatusView?

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(name).shortenedOnMac()
            if let error = status?.lastError, status?.isHidden == false {
                Text(GoogleSentence.shown(error))
                    .font(Theme.Typeface.note)
                    .foregroundStyle(.dazeDanger)
            } else if let role = status?.role.ownLabel {
                Text(role).font(Theme.Typeface.note).foregroundStyle(.dazeMuted)
            }
        }
    }
}

/// Google account and sync details shown on a calendar's settings page.
struct GoogleCalendarSection: View {
    @Environment(AppModel.self) private var model
    @State private var isSharing = false

    let calendar: CalendarView

    var body: some View {
        let google = model.google
        let status = google.status(ofCalendar: calendar.id)
        let account = google.account(ofCalendar: calendar.id)
        Section("Google") {
            if let account {
                LabeledContent("Account") {
                    #if os(macOS)
                        Button(account.displayName) {
                            model.settingsDestination = .accounts(id: account.id)
                        }
                        .buttonStyle(.dazeQuiet)
                    #else
                        Text(account.displayName)
                    #endif
                }
            }
            if let role = status?.role {
                LabeledContent("Access") { Text(role.label) }
            }
            LabeledContent("Last synced") {
                if let last = status?.lastSyncedMs {
                    Text(Date(ms: last), format: .dateTime.month().day().hour().minute())
                } else {
                    Text("Never")
                }
            }
            if let error = status?.lastError {
                SettingsWarning(message: Text(GoogleSentence.shown(error)))
            }
            if google.rights(to: calendar).sharing != .unavailable {
                Button("Sharing") { isSharing = true }
                    .buttonStyle(.dazeSecondary)
                    // Not on the section, which would present it once for each of its rows.
                    .sheet(isPresented: $isSharing) {
                        SharingSheet(
                            calendar: calendar, account: account, google: google,
                            engine: model.engine
                        )
                        .dazeSheet()
                    }
            }
        }
    }
}
