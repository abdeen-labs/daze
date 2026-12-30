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
                    Button("New Calendar…", systemImage: "plus") { sheet = .newCalendar }
                        .buttonStyle(.plain)
                        .foregroundStyle(.dazeAccentInk)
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
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            Section {
                Button("Sign Out…", role: .destructive) { sheet = .signOut }
                    .formButtonStyle()
            }
        }
        .formStyle(.grouped)
        .sheet(item: $sheet) { sheet in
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
                        .font(Theme.Typeface.detailTitle)
                        .textSelection(.enabled)
                        .accessibilityAddTraits(.isHeader)
                    HStack(spacing: Theme.Space.s) {
                        if state == .syncing {
                            ProgressView().controlSize(.mini).accessibilityHidden(true)
                        } else {
                            Image(
                                systemName: state.needsAttention
                                    ? "exclamationmark.circle" : "checkmark.circle"
                            )
                            .foregroundStyle(state.needsAttention ? Color.dazeAccentInk : .secondary)
                            .accessibilityHidden(true)
                        }
                        state.wording
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            } actions: {
                if state == .needsSignIn {
                    Button("Sign In Again…") { google.startSignIn(accountID: account.id) }
                        .mainButtonStyle()
                        .disabled(!google.isConfigured || google.signIn.isUnderWay)
                } else {
                    Button("Sync Now") { Task { await google.sync(accountID: account.id) } }
                        .formButtonStyle()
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
                .foregroundStyle(.secondary)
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
                HStack {
                    Text("Sync issues")
                    CountPill(count: count)
                    Spacer()
                    Image(systemName: "chevron.forward")
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                }
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
        #else
            NavigationLink(value: SettingsDestination.problems) {
                HStack {
                    Text("Sync issues")
                    Spacer()
                    CountPill(count: count)
                }
            }
        #endif
    }
}

/// Permissions not granted when the user signed in.
private struct WithheldPermissionsSection: View {
    let account: AccountView
    let google: GoogleAccounts

    var body: some View {
        if !account.canManageCalendars || !account.canShare {
            Section("Missing Permissions") {
                if !account.canManageCalendars {
                    Label(
                        "Create, rename, and delete calendars",
                        systemImage: "calendar.badge.exclamationmark")
                }
                if !account.canShare {
                    Label("Manage calendar sharing", systemImage: "person.2.slash")
                }
                TextWithActions {
                    Text("Sign in again to grant these permissions.")
                        .foregroundStyle(.secondary)
                } actions: {
                    Button("Allow in Browser…") { google.startSignIn(accountID: account.id) }
                        .formButtonStyle()
                        .disabled(!google.isConfigured || google.signIn.isUnderWay)
                }
            }
        }
    }
}

// MARK: - Calendars

#if os(macOS)
    /// Row for a Google calendar with a visibility toggle and action menu.
    private struct AccountCalendarRow: View {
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
                Toggle(
                    isOn: Binding(
                        get: { shown.visible },
                        set: { visible in Task { await model.setVisible(visible) } })
                ) {
                    CalendarRowLabel(name: shown.name, status: status)
                }
                .toggleStyle(CalendarSwatchToggleStyle(hex: shown.color))
                .help(shown.visible ? "Hide this calendar" : "Show this calendar")
                Spacer(minLength: 0)
                Menu {
                    if rights.canRename { Button("Rename…") { isRenaming = true } }
                    if rights.canRecolor { Button("Change Color…") { isColoring = true } }
                    if rights.sharing != .unavailable {
                        Button("Sharing…") { share(shown) }
                    }
                    Button("Alerts…") { app.settingsDestination = .calendars(id: calendar.id) }
                    if let removal = rights.removal {
                        Divider()
                        Button(
                            removal == .delete ? "Delete…" : "Unsubscribe…", role: .destructive
                        ) { asksToRemove = true }
                    }
                } label: {
                    Image(systemName: "ellipsis")
                        .accessibilityLabel("Options for \(shown.name)")
                }
                .menuStyle(.button)
                .iconButtonStyle()
                .menuIndicator(.hidden)
                .fixedSize()
                .popover(isPresented: $isColoring) {
                    CalendarColorPicker(hex: shown.color) { hex in
                        Task { await model.setColor(hex) }
                    }
                    .padding(Theme.Space.l)
                }
            }
            .onChange(of: calendar) { model.receive(calendar) }
            .alert("Rename Calendar", isPresented: $isRenaming) {
                TextField("Name", text: $model.nameDraft)
                Button("Rename") { Task { await model.commitName() } }
                Button("Cancel", role: .cancel) { model.nameDraft = shown.name }
            } message: {
                if status?.role != .owner {
                    Text("Only changes the name for your account.")
                }
            }
            .confirmationDialog(
                DeleteWording.title(for: shown, removal: rights.removal), isPresented: $asksToRemove
            ) {
                Button(DeleteWording.button(removal: rights.removal), role: .destructive) {
                    let id = calendar.id
                    Task { await commands.perform(.deleteCalendar) { try $0.deleteCalendar(calendarId: id) } }
                }
            } message: {
                Text(DeleteWording.message(for: shown, removal: rights.removal))
            }
        }
    }
#endif

#if os(iOS)
    /// Row linking to a calendar's detail settings.
    private struct AccountCalendarRow: View {
        @Environment(AppModel.self) private var app

        let calendar: CalendarView
        let commands: SettingsCommands
        let share: (CalendarView) -> Void

        var body: some View {
            NavigationLink(value: SettingsDestination.calendars(id: calendar.id)) {
                HStack(spacing: Theme.Space.m) {
                    CalendarMark(hex: calendar.color)
                    CalendarRowLabel(
                        name: calendar.name, status: app.google.status(ofCalendar: calendar.id))
                }
            }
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
                    .font(.caption)
                    .foregroundStyle(.dazeAccentInk)
            } else if let role = status?.role.ownLabel {
                Text(role).font(.caption).foregroundStyle(.secondary)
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
                        .buttonStyle(.link)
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
                Button("Sharing…") { isSharing = true }
                    .formButtonStyle()
                    // Not on the section, which would present it once for each of its rows.
                    .sheet(isPresented: $isSharing) {
                        SharingSheet(
                            calendar: calendar, account: account, google: google,
                            engine: model.engine)
                    }
            }
        }
    }
}
