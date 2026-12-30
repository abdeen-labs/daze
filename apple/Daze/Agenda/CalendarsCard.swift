import DazeFFI
import SwiftUI

#if os(macOS)
    /// Every calendar as a pill in its color. A click shows or hides it.
    struct CalendarsCard: View {
        @Environment(AppModel.self) private var model
        @Environment(\.openWindow) private var openWindow
        @FocusState private var isFocused: Bool
        @State private var contentHeight: CGFloat = 200

        let close: () -> Void

        var body: some View {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    CalendarPills(open: open)
                    ICloudStatusView(connection: model.iCloud).buttonStyle(.dazeSecondary)
                    Button("Add calendar", icon: .plus) { open(.addCalendar) }
                        .buttonStyle(.dazeQuiet)
                        .padding(.leading, -3)
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .onGeometryChange(for: CGFloat.self, of: \.size.height) { contentHeight = $0 }
            }
            .scrollBounceBehavior(.basedOnSize)
            .frame(width: Theme.Agenda.width - 2 * Theme.Agenda.margin)
            .frame(maxHeight: contentHeight)
            .background(.dazeCard)
            .focusable()
            .focusEffectDisabled()
            .focused($isFocused)
            .onAppear { isFocused = true }
            .onKeyPress(.escape) {
                close()
                return .handled
            }
        }

        private func open(_ destination: SettingsDestination) {
            close()
            model.settingsDestination = destination
            openWindow(id: SettingsView.id)
        }
    }
#endif

/// The calendars of every account, as pills that show and hide them.
struct CalendarPills: View {
    @Environment(AppModel.self) private var model

    /// Goes to a page of the settings.
    let open: (SettingsDestination) -> Void

    var body: some View {
        let groups = CalendarGroup.sidebar(calendars: model.calendars, google: model.google)
        if groups.isEmpty {
            #if os(macOS)
                Text("Calendars").font(Theme.Typeface.section)
            #endif
            Text("No calendars yet.").foregroundStyle(.dazeMuted)
        }
        ForEach(groups) { group in
            VStack(alignment: .leading, spacing: Theme.Space.m) {
                CalendarGroupHeader(group: group, isOnlyGroup: groups.count == 1, open: open)
                WrappingLine(spacing: Self.spacing) {
                    ForEach(group.calendars, id: \.id) { calendar in
                        CalendarPill(calendar: calendar, open: open)
                    }
                }
            }
        }
    }

    #if os(macOS)
        private static let spacing = Theme.Control.pillSpacing
    #else
        private static let spacing: CGFloat = 8
    #endif
}

/// The account the calendars belong to, and what is wrong with it.
private struct CalendarGroupHeader: View {
    @Environment(AppModel.self) private var model

    let group: CalendarGroup
    let isOnlyGroup: Bool
    let open: (SettingsDestination) -> Void

    var body: some View {
        let account = group.accountID.flatMap(model.google.account(id:))
        VStack(alignment: .leading, spacing: Theme.Space.xs) {
            #if os(macOS)
                // One group needs no name of its own.
                Text(isOnlyGroup ? String(localized: "Calendars") : group.title)
                    .font(Theme.Typeface.section)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(group.title)
                    .accessibilityAddTraits(.isHeader)
            #else
                Text(group.title)
                    .font(Theme.Typeface.note)
                    .foregroundStyle(.dazeMuted)
                    .accessibilityAddTraits(.isHeader)
            #endif
            if let account {
                let state = model.google.state(of: account)
                let problems = model.google.problemCount(ofAccount: account.id)
                if state.needsAttention {
                    marker(state.wording) { open(.accounts(id: account.id)) }
                }
                if problems > 0 {
                    marker(Text("^[\(problems) sync issue](inflect: true)")) { open(.problems) }
                }
            }
        }
    }

    private func marker(_ text: Text, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: Theme.Space.s) {
                Icon(.alert, size: 16)
                text
            }
            .font(Theme.Typeface.strong)
            .foregroundStyle(.dazeDanger)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
    }
}

private struct CalendarPill: View {
    @Environment(AppModel.self) private var model

    let calendar: CalendarView
    let open: (SettingsDestination) -> Void

    var body: some View {
        let problem = CalendarProblem.message(for: calendar, in: model)
        Toggle(
            isOn: Binding {
                calendar.visible
            } set: {
                model.setVisible($0, calendarID: calendar.id)
            }
        ) {
            HStack(spacing: Theme.Space.s) {
                if let problem {
                    Icon(.alert, size: 15)
                        .accessibilityLabel(Text("Couldn’t refresh: \(problem)"))
                }
                Text(calendar.name)
            }
        }
        .toggleStyle(CalendarPillStyle(hex: calendar.color))
        .help(problem.map { Text("Couldn’t refresh: \($0)") } ?? Text(calendar.name))
        .contextMenu { menu(model.google.rights(to: calendar)) }
    }

    @ViewBuilder private func menu(_ rights: CalendarRights) -> some View {
        if calendar.source == .link || calendar.source == .google {
            Button("Refresh now") { model.refreshCalendar(id: calendar.id) }
            Divider()
        }
        if rights.canRename || rights.canRecolor {
            Button("Edit name and color", action: openSettings)
        }
        if rights.sharing != .unavailable {
            Button("Sharing", action: openSettings)
        }
        Button("Alerts", action: openSettings)
        if let removal = rights.removal {
            Divider()
            Button(
                removal == .unsubscribe ? "Unsubscribe" : "Delete", role: .destructive,
                action: openSettings)
        }
    }

    private func openSettings() { open(.calendars(id: calendar.id)) }
}

/// What keeps a calendar from being refreshed. An account that needs its sign-in says so
/// once, for all of its calendars.
enum CalendarProblem {
    static func message(for calendar: CalendarView, in model: AppModel) -> String? {
        if let error = calendar.link?.lastError { return error }
        guard model.google.account(ofCalendar: calendar.id)?.needsSignIn == false else {
            return nil
        }
        return model.google.status(ofCalendar: calendar.id)?.lastError
            .map(GoogleSentence.shown)
    }
}
