import DazeFFI
import SwiftUI

#if os(macOS)
    /// The accounts page: Google accounts on the left, and the chosen one, or what waits for a
    /// decision, on the right.
    struct AccountsSettingsView: View {
        fileprivate enum Page: Hashable {
            case problems
            case account(String)
        }

        @Environment(AppModel.self) private var model
        /// Comes back when this page is shown again without a particular account.
        @State private var lastPage: Page?

        let commands: SettingsCommands

        var body: some View {
            let google = model.google
            Group {
                if google.accounts.isEmpty {
                    ConnectGoogleView(google: google)
                } else {
                    HStack(spacing: 0) {
                        VStack(spacing: 0) {
                            AccountList(
                                google: google,
                                selection: Binding(get: { page }, set: { if let page = $0 { show(page) } }))
                            Divider()
                            AddAccountBar(google: google)
                        }
                        .frame(width: 220)
                        .background(.background)
                        Divider()
                        VStack(spacing: 0) {
                            SignInBanner(google: google)
                            content
                        }
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                }
            }
            .onChange(of: page, initial: true) { lastPage = page }
        }

        @ViewBuilder private var content: some View {
            switch page {
            case .problems: ProblemsView(commands: commands)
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
            case .accounts(let id?) where model.google.account(id: id) != nil: return .account(id)
            default: break
            }
            // The last one may have been signed out of.
            if case .account(let id)? = lastPage, model.google.account(id: id) != nil {
                return lastPage
            }
            return model.google.accounts.first.map { .account($0.id) }
        }

        private func show(_ page: Page) {
            switch page {
            case .problems: model.settingsDestination = .problems
            case .account(let id): model.settingsDestination = .accounts(id: id)
            }
        }
    }

    // MARK: - The list

    private struct AccountList: View {
        let google: GoogleAccounts
        @Binding var selection: AccountsSettingsView.Page?

        var body: some View {
            List(selection: $selection) {
                Section {
                    HStack {
                        Text("Needs You")
                        Spacer()
                        if !google.problems.isEmpty { CountPill(count: google.problems.count) }
                    }
                    .tag(AccountsSettingsView.Page.problems)
                    .listRowSeparator(.hidden)
                }
                .listSectionSeparator(.hidden)
                Section("Google") {
                    ForEach(google.accounts, id: \.id) { account in
                        AccountListRow(name: account.displayName, state: google.state(of: account))
                            .tag(AccountsSettingsView.Page.account(account.id))
                            .listRowSeparator(.hidden)
                    }
                }
                .listSectionSeparator(.hidden)
            }
            .listStyle(.inset)
            .accessibilityLabel("Accounts")
        }
    }

    private struct AddAccountBar: View {
        let google: GoogleAccounts

        var body: some View {
            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                Button("Add Google Account…", systemImage: "plus") { google.startSignIn() }
                    .buttonStyle(.accessoryBar)
                    .disabled(!google.isConfigured || google.signIn.isUnderWay)
                if !google.isConfigured {
                    Text(SignInWording.notConfigured)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.horizontal, Theme.Space.s)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(Theme.Space.s)
        }
    }
#endif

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
                Image(systemName: "exclamationmark.circle")
                    .foregroundStyle(.dazeAccentInk)
                    .help(state.wording)
                    .accessibilityLabel(state.wording)
            }
        }
    }
}

// MARK: - Signing in

enum SignInWording {
    static let notConfigured: LocalizedStringResource =
        "This copy of Daze wasn’t set up for Google sign-in when it was built, so Google accounts can’t be added."
}

/// The page before there is an account.
struct ConnectGoogleView: View {
    let google: GoogleAccounts

    var body: some View {
        VStack(spacing: Theme.Space.l) {
            Image(systemName: "person.crop.circle.badge.plus")
                .font(.system(size: 40, weight: .light))
                .foregroundStyle(.dazeAccentInk)
                .accessibilityHidden(true)
            Text("Add a Google Account")
                .font(Theme.Typeface.period)
                .accessibilityAddTraits(.isHeader)
            Text(
                google.isConfigured
                    ? Self.invitation
                    : SignInWording.notConfigured
            )
            .foregroundStyle(.secondary)
            .multilineTextAlignment(.center)
            .fixedSize(horizontal: false, vertical: true)
            if google.isConfigured {
                if google.signIn == .idle {
                    Button("Continue in Browser…") { google.startSignIn() }
                        .mainButtonStyle()
                } else {
                    SignInBanner(google: google)
                        .clipShape(.rect(cornerRadius: Theme.Radius.block))
                }
            }
        }
        #if os(macOS)
            .frame(width: 400)
        #else
            .padding(Theme.Space.xxl)
        #endif
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    #if os(macOS)
        private static let invitation: LocalizedStringResource =
            "See and change your Google calendars in Daze. You sign in on Google’s own page in your browser, and the login stays in this Mac’s Keychain."
    #else
        private static let invitation: LocalizedStringResource =
            "See and change your Google calendars in Daze. You sign in on Google’s own page in a browser sheet, and the login stays in this iPhone’s Keychain."
    #endif
}

/// Where a sign-in is, for as long as there is one.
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
                    Text("Finish signing in in your browser.")
                } actions: {
                    Button("Cancel") { google.cancelSignIn() }
                }
            case .finishing:
                BannerRow {
                    ProgressView().controlSize(.small)
                    Text("Getting your calendars…")
                } actions: {
                }
            case .failed(let accountID, let message):
                BannerRow {
                    Image(systemName: "exclamationmark.circle")
                        .foregroundStyle(.dazeAccentInk)
                        .accessibilityHidden(true)
                    Text(message)
                } actions: {
                    Button("Dismiss") { google.dismissSignInFailure() }
                    Button("Try Again…") { google.startSignIn(accountID: accountID) }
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
            actions.formButtonStyle()
        }
        .padding(Theme.Space.l)
        .background(.dayWash(.selected))
        .accessibilityElement(children: .contain)
    }
}

extension AccountState {
    var wording: Text {
        switch self {
        case .needsSignIn: Text("Sign in again to keep syncing")
        case .syncing: Text("Syncing…")
        case .failing(let reason): Text(GoogleSentence.shown(reason))
        case .someFailing(1): Text("1 calendar couldn’t be synced")
        case .someFailing(let count): Text("\(count) calendars couldn’t be synced")
        case .upToDate(let date):
            Text("Up to date as of \(date, format: .relative(presentation: .named))")
        case .notSyncedYet: Text("Not synced yet")
        }
    }
}

#if DEBUG && os(macOS)
    #Preview("Accounts") {
        SettingsPreview(destination: .accounts(id: "studio"), withGoogle: true)
    }

    #Preview("Needs You") {
        SettingsPreview(destination: .problems, withGoogle: true)
    }

    #Preview("No Account") {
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
