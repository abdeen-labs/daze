import DazeFFI
import SwiftUI

struct GeneralSettingsView: View {
    @Environment(AppModel.self) private var model
    @State private var settings: GeneralSettingsModel

    #if os(macOS)
        @State private var loginItem: LoginItemModel

        init(commands: SettingsCommands, loginItem: LoginItemModel) {
            settings = GeneralSettingsModel(commands: commands)
            self.loginItem = loginItem
        }
    #else
        init(commands: SettingsCommands) {
            settings = GeneralSettingsModel(commands: commands)
        }
    #endif

    var body: some View {
        Form {
            Section("New Events") {
                DefaultCalendarPicker(
                    calendars: GeneralSettingsModel.choices(from: model.calendars),
                    selection: settings.settings.value?.defaultCalendarId,
                    hasOtherDevices: model.sync.state.phase == .member
                ) { id in
                    Task { await settings.setDefaultCalendar(id) }
                }
                EventLengthPicker(minutes: settings.settings.value?.defaultEventMinutes) {
                    minutes in
                    Task { await settings.setEventMinutes(minutes) }
                }
            }
            #if os(macOS)
                LoginItemSection(model: loginItem)
            #endif
        }
        .formStyle(.grouped)
        .task(id: model.settingsRevision) { await settings.load() }
    }
}

private struct DefaultCalendarPicker: View {
    let calendars: [CalendarView]
    let selection: String?
    /// Whether the choice goes to other devices, which is when one that doesn't needs a word.
    let hasOtherDevices: Bool
    let onChange: (String) -> Void

    /// iCloud gives a calendar no name that is the same on every device, so choosing one can't
    /// be passed on.
    private var staysHere: Bool {
        hasOtherDevices && calendars.first { $0.id == selection }?.source == .iCloud
    }

    var body: some View {
        if calendars.isEmpty {
            LabeledContent("Default calendar") {
                Text("No calendar accepts new events")
            }
        } else {
            let current = calendars.first { $0.id == selection }
            FormPicker(
                "Default calendar",
                note: staysHere
                    ? Text("An iCloud calendar is the default on this device only. Your other devices keep theirs.")
                    : nil,
                selection: Binding(get: { selection }, set: { if let id = $0 { onChange(id) } }),
                current: current.map { Text($0.name) } ?? Text("None")
            ) {
                // A picker needs a matching choice until the settings have loaded.
                if current == nil {
                    Text("None").tag(selection)
                }
                ForEach(calendars, id: \.id) { calendar in
                    Text(calendar.name).tag(String?.some(calendar.id))
                }
            }
        }
    }
}

private struct EventLengthPicker: View {
    @Environment(\.locale) private var locale

    let minutes: UInt32?
    let onChange: (UInt32) -> Void

    var body: some View {
        let wording = AlertPhrases(locale: locale)
        let current = minutes ?? 60
        FormPicker(
            "Default length",
            selection: Binding(get: { current }, set: { onChange($0) }),
            current: Text(wording.length(minutes: Int(current)))
        ) {
            ForEach(GeneralSettingsModel.lengths(including: current), id: \.self) { minutes in
                Text(wording.length(minutes: Int(minutes))).tag(minutes)
            }
        }
        .disabled(minutes == nil)
    }
}

#if os(macOS)
    private struct LoginItemSection: View {
        let model: LoginItemModel

        var body: some View {
            Section {
                Toggle(
                    isOn: Binding(
                        get: { model.isRequested },
                        set: { on in Task { await model.set(on) } })
                ) {
                    Text("Open at login")
                    Text("Daze sends its own alerts, so they only come while it’s running. It stays in the menu bar when you close its window.")
                }
                .disabled(model.status == nil || model.isChanging)
                if model.status == .requiresApproval {
                    LoginItemProblem(
                        message: "Daze is turned off in System Settings, so it won’t open at login.",
                        openSystemSettings: model.openSystemSettings)
                } else if let failure = model.failure {
                    LoginItemProblem(
                        message: failure, openSystemSettings: model.openSystemSettings)
                }
            }
            .task {
                await model.refresh()
                // Coming back from System Settings, the answer may be different.
                let activations = NotificationCenter.default.notifications(
                    named: NSApplication.didBecomeActiveNotification
                ).map { _ in }
                for await _ in activations { await model.refresh() }
            }
        }
    }

    private struct LoginItemProblem: View {
        let message: LocalizedStringResource
        let openSystemSettings: () -> Void

        var body: some View {
            HStack(alignment: .firstTextBaseline) {
                SettingsWarning(message: Text(message))
                Spacer()
                Button("Open Login Items…", action: openSystemSettings)
                    .formButtonStyle()
            }
        }
    }

    #if DEBUG
        #Preview("General") {
            SettingsView().sampleModel()
        }
    #endif
#endif
