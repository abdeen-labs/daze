#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Sidebar section header showing sync issue badges and attention indicators for Google accounts.
    struct SidebarGroupHeader: View {
        @Environment(AppModel.self) private var model

        let group: CalendarGroup

        var body: some View {
            HStack(spacing: Theme.Space.s) {
                Text(group.title).lineLimit(1).truncationMode(.middle).help(group.title)
                if let account = group.accountID.flatMap(model.google.account(id:)) {
                    Spacer(minLength: 0)
                    AccountMarker(
                        accountID: account.id, state: model.google.state(of: account),
                        problems: model.google.problemCount(ofAccount: account.id))
                }
            }
            // Align with the calendar row markers below.
            .padding(.trailing, Theme.Space.l)
        }
    }

    private struct AccountMarker: View {
        @Environment(AppModel.self) private var model
        @Environment(\.openSettings) private var openSettings

        let accountID: String
        let state: AccountState
        let problems: Int

        var body: some View {
            if problems > 0 {
                MarkerButton(help: problems == 1 ? "1 sync issue" : "\(problems) sync issues") {
                    CountPill(count: problems)
                } action: {
                    open(.problems)
                }
            }
            if state.needsAttention {
                MarkerButton(help: state.wording) {
                    Image(systemName: "exclamationmark.circle").foregroundStyle(.dazeAccentInk)
                } action: {
                    open(.accounts(id: accountID))
                }
            }
        }

        private func open(_ destination: SettingsDestination) {
            model.settingsDestination = destination
            openSettings()
        }
    }

    private struct MarkerButton<Label: View>: View {
        let help: Text
        @ViewBuilder let label: Label
        let action: () -> Void

        init(help: Text, @ViewBuilder label: () -> Label, action: @escaping () -> Void) {
            self.help = help
            self.label = label()
            self.action = action
        }

        init(
            help: LocalizedStringKey, @ViewBuilder label: () -> Label, action: @escaping () -> Void
        ) {
            self.init(help: Text(help), label: label, action: action)
        }

        var body: some View {
            Button(action: action) { label.contentShape(.rect) }
                .buttonStyle(.plain)
                .help(help)
                .accessibilityLabel(help)
        }
    }
#endif
