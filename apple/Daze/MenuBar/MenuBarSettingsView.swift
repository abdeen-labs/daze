#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// The menu bar page: whether Daze is in the menu bar and what the item and its panel show.
    struct MenuBarSettingsView: View {
        @Environment(AppModel.self) private var model
        @Bindable var settings: MenuBarSettings

        var body: some View {
            let options = settings.options
            Form {
                Section {
                    Toggle(isOn: $settings.options.isShown) {
                        LabelWithNote(
                            "Show Daze in the menu bar",
                            note: "Alerts keep working when this is off.")
                    }
                    FormPicker(
                        "Item shows", selection: $settings.options.look,
                        current: Text(options.look.name)
                    ) {
                        ForEach(MenuBarOptions.Look.allCases, id: \.self) { Text($0.name).tag($0) }
                    }
                    .disabled(!options.isShown)
                    Toggle(isOn: $settings.options.showsCallIcon) {
                        LabelWithNote(
                            "Show a video icon when you can join a call",
                            note: "From 10 minutes before the event until it ends.")
                    }
                    .disabled(!options.isShown)
                }
                Section("Next event") {
                    Toggle(
                        "Show the next event and the time left",
                        isOn: $settings.options.showsNextEvent
                    )
                    .disabled(!options.isShown)
                    LeadPicker(lead: $settings.options.lead).disabled(!showsNextEvent)
                    FormPicker(
                        "Title length", selection: $settings.options.titleLimit,
                        current: Text("Up to \(options.titleLimit) characters")
                    ) {
                        ForEach(MenuBarOptions.titleLimits, id: \.self) {
                            Text("Up to \($0) characters").tag($0)
                        }
                    }
                    .disabled(!showsNextEvent || options.hidesTitles)
                    Toggle(isOn: $settings.options.hidesTitles) {
                        LabelWithNote(
                            "Hide titles",
                            note: "Shows only the time left, for example while sharing your screen."
                        )
                    }
                    .disabled(!showsNextEvent)
                }
                Section("Panel") {
                    FormPicker(
                        "Days", selection: $settings.options.days,
                        current: Self.name(days: options.days)
                    ) {
                        ForEach(MenuBarOptions.dayCounts, id: \.self) {
                            Self.name(days: $0).tag($0)
                        }
                    }
                    .disabled(!options.isShown)
                    if model.reminders.isConnected {
                        Toggle(isOn: $settings.options.showsReminders) {
                            LabelWithNote("Reminders", note: "Overdue and due today.")
                        }
                        .disabled(!options.isShown)
                    }
                    if !calendars.isEmpty {
                        VStack(alignment: .leading, spacing: Theme.Space.m) {
                            LabelWithNote(
                                "Calendars", note: "Also used for the next event and calls.")
                            WrappingLine(spacing: Theme.Control.pillSpacing) {
                                ForEach(calendars, id: \.id) { calendar in
                                    Toggle(calendar.name, isOn: isIncluded(calendar.id))
                                        .toggleStyle(CalendarPillStyle(hex: calendar.color))
                                        .help(calendar.name)
                                }
                            }
                        }
                        .opacity(options.isShown ? 1 : 0.5)
                        .disabled(!options.isShown)
                    }
                }
            }
            .formStyle(.daze)
        }

        private var showsNextEvent: Bool {
            settings.options.isShown && settings.options.showsNextEvent
        }

        /// Calendars hidden in Daze never appear in the menu bar, so they aren't offered.
        private var calendars: [CalendarView] { model.calendars.filter(\.visible) }

        private func isIncluded(_ id: String) -> Binding<Bool> {
            Binding {
                !settings.options.hiddenCalendars.contains(id)
            } set: { isOn in
                if isOn {
                    settings.options.hiddenCalendars.remove(id)
                } else {
                    settings.options.hiddenCalendars.insert(id)
                }
            }
        }

        private static func name(days: Int) -> Text {
            switch days {
            case 1: Text("Today")
            case 2: Text("Today and tomorrow")
            default: Text("\(days) days")
            }
        }
    }

    private struct LeadPicker: View {
        @Environment(\.locale) private var locale
        @Binding var lead: MenuBarOptions.Lead

        var body: some View {
            FormPicker("When it appears", selection: $lead, current: name(lead)) {
                ForEach(MenuBarOptions.Lead.allCases, id: \.self) { name($0).tag($0) }
            }
        }

        private func name(_ lead: MenuBarOptions.Lead) -> Text {
            lead == .today
                ? Text("Any time that day")
                : Text("\(AlertPhrases(locale: locale).length(minutes: lead.rawValue)) before")
        }
    }

    #if DEBUG
        #Preview("Menu bar settings") {
            MenuBarSettingsPreview().sampleModel()
        }

        private struct MenuBarSettingsPreview: View {
            @Environment(AppModel.self) private var model

            var body: some View {
                SettingsView().onAppear { model.settingsDestination = .menuBar }
            }
        }
    #endif
#endif
