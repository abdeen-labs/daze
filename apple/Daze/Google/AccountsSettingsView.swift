import DazeFFI
import SwiftUI

#if os(macOS)
    /// Settings view listing iCloud and Google accounts and sync issues.
    struct AccountsSettingsView: View {
        fileprivate enum Page: Hashable {
            case problems
            case iCloud
            case account(String)
        }

        @Environment(AppModel.self) private var model
        /// Restored when returning to this view without an explicit destination.
        @State private var lastPage: Page?

        let commands: SettingsCommands

        var body: some View {
            let google = model.google
            Group {
                if google.accounts.isEmpty, page != .iCloud, page != .problems {
                    FirstAccountView(
                        google: google, iCloud: model.iCloud, connectICloud: connectICloud)
                } else {
                    HStack(alignment: .top, spacing: 0) {
                        VStack(alignment: .leading, spacing: 0) {
                            AccountList(
                                google: google, iCloud: model.iCloud,
                                selection: Binding(
                                    get: { page }, set: { if let page = $0 { show(page) } }))
                            AddAccountButton(
                                google: google, iCloud: model.iCloud, connectICloud: connectICloud
                            )
                            .padding(.horizontal, Theme.Space.xl)
                            .padding(.vertical, Theme.Space.l)
                        }
                        .frame(width: SideList<String, EmptyView>.width)
                        VStack(spacing: 0) {
                            SignInBanner(google: google)
                                .padding(.horizontal, DazeFormStyle.margin)
                            content
                        }
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                }
            }
            .onChange(of: page, initial: true) { lastPage = page }
            .recheckingICloud(model.iCloud)
        }

        @ViewBuilder private var content: some View {
            switch page {
            case .problems: ProblemsView(commands: commands)
            case .iCloud: ICloudAccountView(connection: model.iCloud, commands: commands)
            case .account(let id):
                if let account = model.google.account(id: id) {
                    AccountDetailView(account: account, commands: commands).id(id)
                }
            case nil: Color.clear
            }
        }

        private var page: Page? {
            switch model.settingsDestination {
            case .problems: return .problems
            case .iCloudAccount where model.iCloud.isAccountListed: return .iCloud
            case .accounts(let id?) where model.google.account(id: id) != nil: return .account(id)
            default: break
            }
            // The previously selected account may have been signed out.
            if case .account(let id)? = lastPage, model.google.account(id: id) != nil {
                return lastPage
            }
            if model.iCloud.isAccountListed { return .iCloud }
            return model.google.accounts.first.map { .account($0.id) }
        }

        private func show(_ page: Page) {
            switch page {
            case .problems: model.settingsDestination = .problems
            case .iCloud: model.settingsDestination = .iCloudAccount
            case .account(let id): model.settingsDestination = .accounts(id: id)
            }
        }

        private func connectICloud() {
            Task {
                await model.iCloud.connect()
                show(.iCloud)
            }
        }
    }

    // MARK: - The list

    private struct AccountList: View {
        let google: GoogleAccounts
        let iCloud: ICloudConnection
        @Binding var selection: AccountsSettingsView.Page?

        var body: some View {
            SideList(
                label: "Accounts", selection: $selection,
                values: (google.problems.isEmpty ? [] : [.problems])
                    + (iCloud.isAccountListed ? [.iCloud] : [])
                    + google.accounts.map { .account($0.id) }
            ) {
                if !google.problems.isEmpty || selection == .problems {
                    row(.problems) {
                        HStack {
                            Text("Sync issues")
                            Spacer(minLength: 0)
                            if !google.problems.isEmpty { CountPill(count: google.problems.count) }
                        }
                    }
                }
                if iCloud.isAccountListed {
                    SideHeading(title: String(localized: "Apple"))
                    row(.iCloud) { ICloudAccountRow(connection: iCloud) }
                }
                if !google.accounts.isEmpty {
                    SideHeading(title: String(localized: "Google"))
                    ForEach(google.accounts, id: \.id) { account in
                        row(.account(account.id)) {
                            AccountListRow(
                                name: account.displayName, state: google.state(of: account))
                        }
                    }
                }
            }
        }

        private func row(
            _ page: AccountsSettingsView.Page, @ViewBuilder label: () -> some View
        ) -> some View {
            Button { selection = page } label: { label() }
                .buttonStyle(SideRowStyle(isSelected: selection == page))
                .accessibilityAddTraits(selection == page ? .isSelected : [])
        }
    }

#endif

/// Button or menu to add a Google account (or iCloud when not yet connected).
struct AddAccountButton: View {
    let google: GoogleAccounts
    let iCloud: ICloudConnection
    let connectICloud: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.m) {
            if iCloud.state == .notAsked {
                ActionMenu(style: .dazeSecondary, edge: .leading) {
                    Label("Add account", icon: .plus)
                } rows: {
                    CommandButton("iCloud", action: connectICloud)
                    CommandButton("Google") { google.startSignIn() }
                        .disabled(!canAddGoogle)
                }
                .disabled(iCloud.isAsking)
            } else {
                Button("Add Google account", icon: .plus) { google.startSignIn() }
                    .buttonStyle(.dazeSecondary)
                    .disabled(!canAddGoogle)
            }
            if !google.isConfigured { FormNote(Text(SignInWording.notConfigured)) }
        }
    }

    private var canAddGoogle: Bool { google.isConfigured && !google.signIn.isUnderWay }
}

struct AccountListRow: View {
    let name: String
    let state: AccountState

    var body: some View {
        HStack(spacing: Theme.Space.s) {
            Text(name).shortenedOnMac(.middle).help(name)
            Spacer(minLength: 0)
            if state == .syncing {
                ProgressView().controlSize(.mini).accessibilityLabel("Syncing")
            } else if state.needsAttention {
                Icon(.alert, size: 15)
                    .foregroundStyle(.dazeDanger)
                    .help(state.wording)
                    .accessibilityLabel(state.wording)
            }
        }
    }
}

// MARK: - Signing in

enum SignInWording {
    static let notConfigured: LocalizedStringResource =
        "Google sign-in isn’t configured in this build."
}

/// Empty state shown before any account is connected.
struct FirstAccountView: View {
    let google: GoogleAccounts
    let iCloud: ICloudConnection
    let connectICloud: () -> Void

    var body: some View {
        let offersICloud = iCloud.state == .notAsked
        EmptyPage(
            "Add an account", icon: .personAdd,
            message: Text(
                google.isConfigured || offersICloud ? Self.invitation : SignInWording.notConfigured)
        ) {
            if offersICloud {
                Button("Connect iCloud", action: connectICloud)
                    .buttonStyle(.dazePrimary)
                    .disabled(iCloud.isAsking)
            }
            if google.isConfigured {
                if google.signIn == .idle {
                    Button("Sign in with Google") { google.startSignIn() }
                        .buttonStyle(DazeButtonStyle(kind: offersICloud ? .secondary : .primary))
                } else {
                    SignInBanner(google: google).frame(maxWidth: 420)
                }
            }
        }
    }

    private static let invitation: LocalizedStringResource =
        "Connect an account to view and edit your calendars in Daze."
}

/// Status banner displayed while a Google sign-in is in progress or failed.
struct SignInBanner: View {
    let google: GoogleAccounts

    var body: some View {
        Group {
            switch google.signIn {
            case .idle:
                EmptyView()
            case .inBrowser:
                BannerRow {
                    ProgressView().controlSize(.small)
                    Text("Complete sign-in in your browser.")
                } actions: {
                    Button("Cancel") { google.cancelSignIn() }
                }
            case .finishing:
                BannerRow {
                    ProgressView().controlSize(.small)
                    Text("Loading calendars…")
                } actions: {
                }
            case .failed(let accountID, let message):
                BannerRow {
                    Icon(.alert)
                        .foregroundStyle(.dazeAccent)
                        .accessibilityHidden(true)
                    Text(message)
                } actions: {
                    Button("Dismiss") { google.dismissSignInFailure() }
                    Button("Try again") { google.startSignIn(accountID: accountID) }
                }
            }
        }
    }
}

private struct BannerRow<Content: View, Actions: View>: View {
    @ViewBuilder let content: Content
    @ViewBuilder let actions: Actions

    var body: some View {
        TextWithActions {
            HStack(spacing: Theme.Space.m) {
                content.fixedSize(horizontal: false, vertical: true)
            }
        } actions: {
            actions.buttonStyle(.dazeSmall)
        }
        .padding(Theme.Space.l)
        .background(.dazeToday, in: .rect(cornerRadius: Theme.Radius.lane))
        .accessibilityElement(children: .contain)
    }
}

extension AccountState {
    var wording: Text {
        switch self {
        case .needsSignIn: Text("Sign in again to sync")
        case .syncing: Text("Syncing…")
        case .failing(let reason): Text(GoogleSentence.shown(reason))
        case .someFailing(1): Text("1 calendar failed to sync")
        case .someFailing(let count): Text("\(count) calendars failed to sync")
        case .upToDate(let date):
            Text("Synced \(date, format: .relative(presentation: .named))")
        case .notSyncedYet: Text("Not synced yet")
        }
    }
}

#if DEBUG && os(macOS)
    #Preview("Accounts") {
        SettingsPreview(destination: .accounts(id: "studio"), withGoogle: true)
    }

    #Preview("Sync issues") {
        SettingsPreview(destination: .problems, withGoogle: true)
    }

    #Preview("No account") {
        SettingsPreview(destination: .accounts(id: nil), withGoogle: false)
    }

    private struct SettingsPreview: View {
        @State private var model: AppModel

        init(destination: SettingsDestination, withGoogle: Bool) {
            let model = AppModel.sample(withGoogle: withGoogle)
            model.settingsDestination = destination
            self.model = model
        }

        var body: some View {
            AccountsSettingsView(commands: SettingsCommands(engine: model.engine))
                .environment(model)
                .frame(width: 700, height: 560)
                .task { await model.start() }
        }
    }
#endif
