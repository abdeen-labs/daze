import DazeFFI
import SwiftUI

/// Who can see or change a calendar, and what each of them can do.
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
            NavigationStack {
                ScrollView {
                    VStack(alignment: .leading, spacing: Theme.Space.xl) { content }
                        .padding(Theme.Space.xl)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .scrollDismissesKeyboard(.interactively)
                .navigationTitle("Sharing")
                .navigationBarTitleDisplayMode(.inline)
                .keepsBarButtons()
                .toolbar {
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Done") { dismiss() }
                    }
                }
            }
        #endif
    }

    @ViewBuilder private var content: some View {
        HStack(spacing: Theme.Space.m) {
            CalendarMark(hex: calendar.color)
            Text("Sharing “\(calendar.name)”")
                .font(Theme.Typeface.detailTitle)
                .accessibilityAddTraits(.isHeader)
        }
        if account?.needsSignIn == true {
            SharingBlocked(
                reason: "Sign in to this Google account again to see who has access.",
                button: "Sign In Again…", signIn: signIn)
        } else if google.rights(to: calendar).sharing == .needsPermission {
            SharingBlocked(
                reason: "You didn’t let Daze manage sharing when you signed in. Sign in again and select that permission.",
                button: "Allow in Browser…", signIn: signIn)
        } else {
            SharingContent(model: model)
                .task { await model.load() }
        }
    }

    private func signIn() {
        google.startSignIn(accountID: account?.id)
        // The page behind the sheet shows how the sign-in goes.
        if let id = account?.id { app.settingsDestination = .accounts(id: id) }
        dismiss()
    }
}

private struct SharingBlocked: View {
    let reason: LocalizedStringKey
    let button: LocalizedStringKey
    let signIn: () -> Void

    var body: some View {
        Text(reason).fixedSize(horizontal: false, vertical: true)
        Button(button, action: signIn)
            .formButtonStyle()
    }
}

private struct SharingContent: View {
    @Bindable var model: SharingModel

    var body: some View {
        switch model.phase {
        case .loading:
            HStack(spacing: Theme.Space.m) {
                ProgressView().controlSize(.small)
                Text("Loading who has access…").foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, minHeight: 120)
        case .failed(let message):
            VStack(spacing: Theme.Space.l) {
                Text(message).multilineTextAlignment(.center)
                Button("Try Again") { Task { await model.load() } }
                    .formButtonStyle()
            }
            .frame(maxWidth: .infinity, minHeight: 120)
        case .loaded:
            VStack(alignment: .leading, spacing: 0) {
                ForEach(model.rules, id: \.id) { rule in
                    SharingRow(model: model, rule: rule)
                    if rule.id != model.rules.last?.id { Divider() }
                }
            }
            Divider()
            AddPersonFields(model: model)
            Toggle("Google emails people when you give or change their access", isOn: $model.notifies)
            if let failure = model.failure { SettingsWarning(message: Text(failure)) }
        }
    }
}

private struct SharingRow: View {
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
                    .padding(.leading, Theme.Detail.iconColumn)
                }
            #endif
        }
        .disabled(model.busy.contains(rule.id))
        .padding(.vertical, Theme.Space.m)
    }

    @ViewBuilder private var who: some View {
        Image(systemName: rule.grantee.symbol)
            .foregroundStyle(.secondary)
            .frame(width: Theme.Detail.iconColumn)
            .accessibilityHidden(true)
        Text(rule.grantee.title)
            .shortenedOnMac()
            .truncationMode(.middle)
        if model.isOwn(rule) { Text("You").foregroundStyle(.secondary) }
    }

    @ViewBuilder private var access: some View {
        if model.canChange(rule) {
            RolePicker(
                title: "What \(rule.grantee.title) can do", role: rule.role,
                roles: SharingModel.roles(for: rule)
            ) { role in
                Task { await model.setRole(role, of: rule) }
            }
            Button("Remove \(rule.grantee.title)", systemImage: "xmark") {
                Task { await model.remove(rule) }
            }
            .iconButtonStyle()
            .help("Stop sharing")
        } else {
            Text(rule.role.label).foregroundStyle(.secondary)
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
                Text("Share with someone else").font(.headline)
                Spacer()
                Picker("Kind", selection: $model.newKind) {
                    Text("Person").tag(SharingModel.Kind.person)
                    Text("Group").tag(SharingModel.Kind.group)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .fixedSize()
            }
            ControlRow(spacing: Theme.Space.m) {
                TextField(
                    "Email address", text: $model.newAddress,
                    prompt: Text(verbatim: "name@example.com")
                )
                .labelsHidden()
                .autocorrectionDisabled()
                .emailEntry()
                .fillsControlRow()
                #if os(iOS)
                    .textFieldStyle(.roundedBorder)
                #endif
                .onSubmit(add)
                RolePicker(
                    title: "What they can do", role: model.newRole, roles: SharingModel.allRoles
                ) { model.newRole = $0 }
                Button("Share", action: add)
                        .formButtonStyle()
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

    fileprivate var symbol: String {
        switch self {
        case .everyone: "globe"
        case .user: "person"
        case .group: "person.2"
        case .domain: "building.2"
        }
    }
}
