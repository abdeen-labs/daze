import DazeFFI
import SwiftUI

/// Sheet for viewing and editing calendar sharing permissions.
struct SharingSheet: View {
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss
    @State private var model: SharingModel

    let calendar: CalendarView
    let account: AccountView?
    let google: GoogleAccounts

    init(
        calendar: CalendarView, account: AccountView?, google: GoogleAccounts,
        engine: EngineClient
    ) {
        self.calendar = calendar
        self.account = account
        self.google = google
        model = SharingModel(
            calendarID: calendar.id, ownAddress: account?.name, engine: engine)
    }

    var body: some View {
        #if os(macOS)
            VStack(alignment: .leading, spacing: Theme.Space.xl) {
                content
                HStack {
                    Spacer()
                    Button("Done") { dismiss() }
                        .buttonStyle(.dazePrimary)
                        .keyboardShortcut(.defaultAction)
                }
            }
            .padding(Theme.Space.xxl)
            .frame(width: 600)
        #else
            PhoneSheet("Sharing", confirm: "Done", action: { dismiss() }) {
                ScrollView {
                    VStack(alignment: .leading, spacing: Theme.Space.xl) { content }
                        .padding(.horizontal, Theme.Phone.margin)
                        .padding(.bottom, Theme.Space.xxl)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .scrollDismissesKeyboard(.interactively)
                .fadesScrollEdges()
            }
        #endif
    }

    @ViewBuilder private var content: some View {
        HStack(spacing: Theme.Space.m) {
            CalendarDot(hex: calendar.color, size: 14)
            #if os(macOS)
                Text("Sharing “\(calendar.name)”")
                    .font(Theme.Typeface.page)
                    .accessibilityAddTraits(.isHeader)
            #else
                Text(calendar.name).font(Theme.Typeface.section)
            #endif
        }
        if account?.needsSignIn == true {
            SharingBlocked(
                reason: "Sign in to this Google account again to view sharing settings.",
                button: "Sign in again", signIn: signIn)
        } else if google.rights(to: calendar).sharing == .needsPermission {
            SharingBlocked(
                reason: "Daze doesn’t have permission to manage sharing. Sign in again to grant it.",
                button: "Allow in browser", signIn: signIn)
        } else {
            SharingContent(model: model)
                .task { await model.load() }
        }
    }

    private func signIn() {
        google.startSignIn(accountID: account?.id)
        // The account page behind the sheet displays sign-in progress.
        if let id = account?.id { app.settingsDestination = .accounts(id: id) }
        dismiss()
    }
}

/// Horizontal 1pt divider for sheets.
struct SheetLine: View {
    var body: some View {
        Rectangle().fill(.dazeLine).frame(height: 1).accessibilityHidden(true)
    }
}

private struct SharingBlocked: View {
    let reason: LocalizedStringKey
    let button: LocalizedStringKey
    let signIn: () -> Void

    var body: some View {
        Text(reason).fixedSize(horizontal: false, vertical: true)
        Button(button, action: signIn)
            .buttonStyle(.dazeSecondary)
    }
}

private struct SharingContent: View {
    @Bindable var model: SharingModel

    var body: some View {
        switch model.phase {
        case .loading:
            HStack(spacing: Theme.Space.m) {
                ProgressView().controlSize(.small)
                Text("Loading…").foregroundStyle(.dazeMuted)
            }
            .frame(maxWidth: .infinity, minHeight: 120)
        case .failed(let message):
            VStack(spacing: Theme.Space.l) {
                Text(message).multilineTextAlignment(.center)
                Button("Try again") { Task { await model.load() } }
                    .buttonStyle(.dazeSecondary)
            }
            .frame(maxWidth: .infinity, minHeight: 120)
        case .loaded:
            VStack(alignment: .leading, spacing: 0) {
                ForEach(model.rules, id: \.id) { rule in
                    SharingRow(model: model, rule: rule)
                    if rule.id != model.rules.last?.id { SheetLine() }
                }
            }
            SheetLine()
            AddPersonFields(model: model)
            Toggle("Notify people by email", isOn: $model.notifies)
                .toggleStyle(.dazeCheck)
            if let failure = model.failure { SettingsWarning(message: Text(failure)) }
        }
    }
}

private struct SharingRow: View {
    static let iconColumn: CGFloat = 26

    let model: SharingModel
    let rule: SharingRuleView

    var body: some View {
        Group {
            #if os(macOS)
                HStack(spacing: Theme.Space.m) {
                    who
                    Spacer(minLength: Theme.Space.m)
                    access
                }
            #else
                VStack(alignment: .leading, spacing: Theme.Space.s) {
                    HStack(spacing: Theme.Space.m) { who }
                    HStack(spacing: Theme.Space.m) {
                        access
                        Spacer(minLength: 0)
                    }
                    .padding(.leading, SharingRow.iconColumn)
                }
            #endif
        }
        .disabled(model.busy.contains(rule.id))
        .padding(.vertical, Theme.Space.m)
    }

    @ViewBuilder private var who: some View {
        Icon(rule.grantee.icon)
            .foregroundStyle(.dazeMuted)
            .frame(width: SharingRow.iconColumn)
            .accessibilityHidden(true)
        Text(rule.grantee.title)
            .shortenedOnMac()
            .truncationMode(.middle)
        if model.isOwn(rule) { Text("You").foregroundStyle(.dazeMuted) }
    }

    @ViewBuilder private var access: some View {
        if model.canChange(rule) {
            RolePicker(
                title: "Permission for \(rule.grantee.title)", role: rule.role,
                roles: SharingModel.roles(for: rule)
            ) { role in
                Task { await model.setRole(role, of: rule) }
            }
            Button("Remove \(rule.grantee.title)", icon: .close) {
                Task { await model.remove(rule) }
            }
            .buttonStyle(.dazeSmallIcon)
            .help("Stop sharing")
        } else {
            Text(rule.role.label).foregroundStyle(.dazeMuted)
        }
    }
}

private struct RolePicker: View {
    let title: LocalizedStringKey
    let role: AccessRoleView
    let roles: [AccessRoleView]
    let choose: (AccessRoleView) -> Void

    var body: some View {
        ChoiceMenu(
            title, selection: Binding(get: { role }, set: { choose($0) }),
            current: Text(role.label)
        ) {
            ForEach(roles, id: \.self) { Text($0.label).tag($0) }
        }
    }
}

private struct AddPersonFields: View {
    @Bindable var model: SharingModel

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.m) {
            HStack {
                Text("Add people").font(Theme.Typeface.section)
                Spacer()
                SegmentedChoice(
                    label: "Kind", selection: $model.newKind, choices: [.person, .group]
                ) { $0 == .person ? Text("Person") : Text("Group") }
            }
            WrappingLine(spacing: Theme.Space.m) {
                TextField(
                    "Email address", text: $model.newAddress,
                    prompt: Text(verbatim: "name@example.com")
                )
                .labelsHidden()
                .autocorrectionDisabled()
                .emailEntry()
                .onSubmit(add)
                .fieldSurface("Email address")
                .frame(minWidth: 200)
                .fillsLine()
                RolePicker(
                    title: "Permission", role: model.newRole, roles: SharingModel.allRoles
                ) { model.newRole = $0 }
                Button("Share", action: add)
                    .buttonStyle(.dazePrimary)
                    .disabled(!model.canAdd)
            }
        }
    }

    private func add() {
        Task { await model.add() }
    }
}

extension GranteeView {
    fileprivate var title: String {
        switch self {
        case .everyone: String(localized: "Everyone")
        case .user(let email), .group(let email): email
        case .domain(let name): String(localized: "Everyone at \(name)")
        }
    }

    fileprivate var icon: DazeIcon {
        switch self {
        case .everyone: .globe
        case .user: .person
        case .group: .people
        case .domain: .building
        }
    }
}
