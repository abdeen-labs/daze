import DazeFFI
import SwiftUI

/// Detail form for viewing and editing a single calendar's settings.
struct CalendarDetailView: View {
    @Environment(AppModel.self) private var app
    @State private var model: CalendarDetailModel
    @State private var appDefaults: AlertDefaultsView?
    @State private var merging: CalendarView?

    let calendar: CalendarView
    let commands: SettingsCommands
    let delete: () -> Void

    init(calendar: CalendarView, commands: SettingsCommands, delete: @escaping () -> Void) {
        self.calendar = calendar
        self.commands = commands
        self.delete = delete
        model = CalendarDetailModel(calendar: calendar, commands: commands)
    }

    var body: some View {
        let shown = model.calendar.value
        let rights = app.google.rights(to: shown)
        let merge = app.merge(of: calendar)
        ScrollViewReader { proxy in
            form(shown, rights: rights, merge: merge)
                // Scroll to the merge progress section at the top when a merge starts from the bottom button.
                .onChange(of: merge?.sourceId) { _, id in
                    if id != nil {
                        Theme.Motion.run(Theme.Motion.page) {
                            proxy.scrollTo(MergeSection.place, anchor: .center)
                        }
                    }
                }
        }
        .mergesCalendar($merging, commands: commands)
        .onChange(of: calendar) { model.receive(calendar) }
        .task(id: app.alertsRevision) {
            appDefaults = await commands.perform(.loadSettings) {
                try $0.alertSettings().appDefaults
            }
        }
    }

    private func form(_ shown: CalendarView, rights: CalendarRights, merge: MergeView?) -> some View
    {
        Form {
            if let merge { MergeSection(merge: merge, commands: commands) }
            CalendarIdentitySection(model: model, rights: rights)
            if shown.source == .google { GoogleCalendarSection(calendar: shown) }
            if let link = shown.link {
                LinkSection(
                    address: link.displayUrl, lastFetchedMs: link.lastFetchedMs,
                    problem: model.linkProblem, isRefreshing: model.isRefreshing
                ) {
                    Task { await model.refresh() }
                }
            }
            if !shown.muted { CalendarAlertsSection(model: model, appDefaults: appDefaults) }
            if let removal = rights.removal, merge == nil {
                Section {
                    if app.canMerge(calendar) {
                        Button("Merge into another calendar") { merging = calendar }
                            .buttonStyle(.dazeSecondary)
                    }
                    Button(
                        removal == .unsubscribe ? "Unsubscribe" : "Delete calendar",
                        role: .destructive, action: delete
                    )
                    .buttonStyle(.dazeSecondary)
                }
            }
        }
        .formStyle(.daze)
    }
}

private struct CalendarIdentitySection: View {
    @Environment(\.appearsActive) private var appearsActive
    @FocusState private var isNaming: Bool

    @Bindable var model: CalendarDetailModel
    let rights: CalendarRights

    var body: some View {
        let calendar = model.calendar.value
        Section {
            if rights.canRename {
                LabeledTextField("Name", text: $model.nameDraft)
                    .focused($isNaming)
                    .onSubmit(commit)
                    .onChange(of: isNaming) { if !isNaming { commit() } }
                    .onChange(of: appearsActive) { if !appearsActive { commit() } }
                    .onDisappear(perform: commit)
            } else {
                LabeledContent("Name", value: calendar.name)
            }
            if rights.canRecolor {
                ColorField(hex: calendar.color, note: ColorWording.note(for: calendar.source)) {
                    hex in Task { await model.setColor(hex) }
                }
            }
            Toggle(
                isOn: Binding(
                    get: { calendar.visible },
                    set: { visible in Task { await model.setVisible(visible) } })
            ) {
                LabelWithNote(
                    "Show in calendar", note: "Hidden calendars still trigger alerts.")
            }
            Toggle(
                isOn: Binding(
                    get: { !calendar.muted },
                    set: { alerts in Task { await model.setMuted(!alerts) } })
            ) {
                LabelWithNote(
                    "Alerts", note: "When off, all alerts for this calendar are silenced.")
            }
        }
    }

    private func commit() {
        Task { await model.commitName() }
    }
}

private struct LinkSection: View {
    let address: String
    let lastFetchedMs: Int64?
    let problem: String?
    let isRefreshing: Bool
    let refresh: () -> Void

    private var refreshButton: some View {
        Button("Refresh now", action: refresh)
            .buttonStyle(.dazeSmall)
            .disabled(isRefreshing)
    }

    var body: some View {
        Section("Subscription") {
            LabeledContent("Address") {
                Text(address)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
                    .help("Full URL hidden for privacy.")
            }
            LabeledContent("Last refreshed") {
                HStack(spacing: 8) {
                    if isRefreshing {
                        ProgressView()
                            .controlSize(.small)
                            .accessibilityLabel("Refreshing")
                    }
                    if let lastFetchedMs {
                        Text(Date(ms: lastFetchedMs), format: .dateTime.month().day().hour().minute())
                    } else {
                        Text("Never")
                    }
                    #if os(macOS)
                        refreshButton
                    #endif
                }
            }
            #if os(iOS)
                refreshButton
            #endif
            if let problem {
                SettingsWarning(message: Text(problem))
            }
        }
    }
}

/// Form field for selecting a calendar's color; stacks swatches on their own line on iPhone.
struct ColorField: View {
    let hex: String
    var note: LocalizedStringResource?
    let onChange: (String) -> Void

    var body: some View {
        #if os(macOS)
            LabeledContent {
                CalendarColorPicker(hex: hex, onChange: onChange)
            } label: {
                Text("Color")
                if let note { FormNote(Text(note)) }
            }
        #else
            VStack(alignment: .leading, spacing: Theme.Space.s) {
                Text("Color")
                CalendarColorPicker(hex: hex, onChange: onChange)
                if let note { FormNote(Text(note)) }
            }
        #endif
    }
}

/// Note indicating where calendar color changes sync (Daze does not keep local color overrides).
nonisolated enum ColorWording {
    static func note(for source: CalendarSource) -> LocalizedStringResource? {
        switch source {
        case .google: "Also changes in Google Calendar."
        case .iCloud: "Also changes in Apple Calendar."
        case .local, .link, .birthdays: nil
        }
    }
}

private struct CalendarAlertsSection: View {
    @Environment(\.locale) private var locale

    let model: CalendarDetailModel
    let appDefaults: AlertDefaultsView?

    var body: some View {
        let own = model.calendar.value.defaultAlerts
        Section("Default alerts") {
            FormPicker(
                "Alerts",
                selection: Binding(
                    get: { own != nil },
                    set: { usesOwn in
                        guard let appDefaults else { return }
                        Task { await model.setUsesOwnAlerts(usesOwn, appDefaults: appDefaults) }
                    }),
                current: own == nil ? Text("App default") : Text("Custom")
            ) {
                Text("App default").tag(false)
                Text("Custom").tag(true)
            }
            .disabled(appDefaults == nil)
            if own == nil, let appDefaults {
                let wording = AlertPhrases(locale: locale)
                LabeledContent("Timed events") { AlertSummary(appDefaults.timed, wording) }
                LabeledContent("All-day events") { AlertSummary(appDefaults.allDay, wording) }
            }
        }
        if let own {
            Section("Timed events") {
                AlertListEditor(own.timed, kind: .timed) { alerts in
                    Task { await model.setTimedAlerts(alerts) }
                }
            }
            Section("All-day events") {
                AlertListEditor(own.allDay, kind: .allDay) { alerts in
                    Task { await model.setAllDayAlerts(alerts) }
                }
            }
        }
    }
}

private struct AlertSummary: View {
    let alerts: [AlertSpecView]
    let wording: AlertPhrases

    init(_ alerts: [AlertSpecView], _ wording: AlertPhrases) {
        self.alerts = alerts
        self.wording = wording
    }

    var body: some View {
        if alerts.isEmpty {
            Text("No alerts")
        } else {
            Text(wording.alerts(alerts)).multilineTextAlignment(.trailing)
        }
    }
}
