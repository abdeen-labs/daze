import DazeFFI
import SwiftUI

/// Everything about one calendar.
struct CalendarDetailView: View {
    @Environment(AppModel.self) private var app
    @State private var model: CalendarDetailModel
    @State private var appDefaults: AlertDefaultsView?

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
        Form {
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
            CalendarAlertsSection(model: model, appDefaults: appDefaults)
            if let removal = rights.removal {
                Section {
                    Button(
                        removal == .unsubscribe ? "Unsubscribe…" : "Delete Calendar…",
                        role: .destructive, action: delete
                    )
                    .formButtonStyle()
                }
            }
        }
        .formStyle(.grouped)
        .onChange(of: calendar) { model.receive(calendar) }
        .task(id: app.alertsRevision) {
            appDefaults = await commands.perform(.loadSettings) {
                try $0.alertSettings().appDefaults
            }
        }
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
                ColorField(hex: calendar.color) { hex in Task { await model.setColor(hex) } }
            }
            Toggle(
                isOn: Binding(
                    get: { calendar.visible },
                    set: { visible in Task { await model.setVisible(visible) } })
            ) {
                Text("Show in calendar")
                Text("Alerts still come while a calendar is hidden.")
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
        Button("Refresh Now", action: refresh)
            .formButtonStyle(small: true)
            .disabled(isRefreshing)
    }

    var body: some View {
        Section("Subscription") {
            LabeledContent("Address") {
                Text(address)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
                    .help("Only the site is shown, because a calendar’s full link can be private.")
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

/// A calendar's color in a form. The swatches need a line of their own on iPhone.
struct ColorField: View {
    let hex: String
    let onChange: (String) -> Void

    var body: some View {
        #if os(macOS)
            LabeledContent("Color") { CalendarColorPicker(hex: hex, onChange: onChange) }
        #else
            VStack(alignment: .leading, spacing: Theme.Space.s) {
                Text("Color")
                CalendarColorPicker(hex: hex, onChange: onChange)
            }
        #endif
    }
}

private struct CalendarAlertsSection: View {
    @Environment(\.locale) private var locale

    let model: CalendarDetailModel
    let appDefaults: AlertDefaultsView?

    var body: some View {
        let own = model.calendar.value.defaultAlerts
        Section("Default Alerts") {
            FormPicker(
                "Alerts",
                selection: Binding(
                    get: { own != nil },
                    set: { usesOwn in
                        guard let appDefaults else { return }
                        Task { await model.setUsesOwnAlerts(usesOwn, appDefaults: appDefaults) }
                    }),
                current: own == nil ? Text("Same as app default") : Text("Set for this calendar")
            ) {
                Text("Same as app default").tag(false)
                Text("Set for this calendar").tag(true)
            }
            .disabled(appDefaults == nil)
            if own == nil, let appDefaults {
                let wording = AlertPhrases(locale: locale)
                LabeledContent("Timed events") { AlertSummary(appDefaults.timed, wording) }
                LabeledContent("All-day events") { AlertSummary(appDefaults.allDay, wording) }
            }
        }
        if let own {
            Section("Timed Events") {
                AlertListEditor(own.timed, kind: .timed) { alerts in
                    Task { await model.setTimedAlerts(alerts) }
                }
            }
            Section("All-Day Events") {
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
