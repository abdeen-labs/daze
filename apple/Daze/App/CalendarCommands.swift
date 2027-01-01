#if os(macOS)
    import DazeFFI
    import SwiftUI

    extension FocusedValues {
        /// Active `AppModel` while the main calendar window is key; nil disables calendar shortcuts
        /// in other windows such as Settings.
        @Entry var calendarWindow: AppModel?
    }

    /// Menu bar calendar commands. Return, Delete, Tab, and plain arrow keys are handled
    /// directly by the calendar views so they don't intercept text fields.
    struct CalendarCommands: Commands {
        @FocusedValue(\.calendarWindow) private var window
        @Environment(\.openWindow) private var openWindow

        let model: AppModel

        var body: some Commands {
            CommandGroup(replacing: .appSettings) {
                Button("Settings…") { openWindow(id: SettingsView.id) }
                    .keyboardShortcut(",")
            }

            CommandGroup(after: .appInfo) {
                if model.updates.isAvailable {
                    Button("Check for updates…") { model.checkForUpdates(openWindow) }
                        .disabled(!model.updates.canCheck)
                }
            }

            CommandGroup(replacing: .newItem) {
                Button("New event") {
                    openWindow(id: MainWindow.id)
                    model.createEvent()
                }
                .keyboardShortcut("n")
                .disabled(isEditing)
                Button("New reminder") {
                    guard model.reminders.isConnected else {
                        // Direct the user to Reminders settings rather than requesting permission implicitly.
                        model.settingsDestination = .reminders
                        openWindow(id: SettingsView.id)
                        return
                    }
                    openWindow(id: MainWindow.id)
                    model.createReminder()
                }
                .keyboardShortcut("n", modifiers: [.command, .shift])
                .disabled(isEditing)
            }

            CommandGroup(after: .textEditing) {
                Button("Search events…") {
                    openWindow(id: MainWindow.id)
                    model.showsSearch = true
                }
                .keyboardShortcut("f")
                .disabled(isEditing)
            }

            CommandGroup(before: .sidebar) {
                @Bindable var model = model
                Toggle("Show sidebar", isOn: $model.showsAgenda)
                    .keyboardShortcut("s")
                    .disabled(isInactive)
                Divider()
                ForEach(ViewMode.allCases) { mode in
                    Toggle(isOn: isShowing(mode)) { Text(mode.label) }
                        .keyboardShortcut(shortcut(for: mode))
                }
                .disabled(isInactive)
                Divider()
            }

            CommandMenu("Go") {
                Group {
                    Button("Previous") { model.movePeriod(by: -1) }
                        .keyboardShortcut(.leftArrow)
                    Button("Next") { model.movePeriod(by: 1) }
                        .keyboardShortcut(.rightArrow)
                    Divider()
                    Button("Today") { model.goToToday() }
                        .keyboardShortcut("t")
                }
                .disabled(isInactive)
            }

            CommandMenu("Event") {
                Button("Open") {
                    if model.selectedReminder == nil {
                        model.openSelectedEvent()
                    } else {
                        model.openSelectedReminder()
                    }
                }
                .disabled(isInactive || model.selectedOccurrence == nil && model.selectedReminder == nil)
                Button("Edit…") {
                    if let occurrence = model.selectedOccurrence { model.edit(occurrence) }
                    if let entry = model.selectedReminder { model.edit(entry.reminder) }
                }
                .keyboardShortcut("e")
                .disabled(isInactive || !canEditSelection)
                Button("Copy without guests…") {
                    if let occurrence = model.selectedOccurrence {
                        model.copyWithoutGuests(occurrence)
                    }
                }
                .disabled(isInactive || model.selectedOccurrence?.canCopyWithoutGuests != true)
                Button(isSelectionCompleted ? "Mark as incomplete" : "Mark as completed") {
                    if let entry = model.selectedReminder { model.reminders.toggle(entry.reminder) }
                }
                .disabled(isInactive || !(model.selectedReminder?.reminder.canEdit ?? false))
                Button("Join call") {
                    if let event = model.eventToJoin { Task { await model.join(event) } }
                }
                .keyboardShortcut("j")
                .disabled(isEditing || model.eventToJoin == nil)
                Divider()
                Button("Delete…") {
                    if let occurrence = model.selectedOccurrence { model.delete(occurrence) }
                    if let entry = model.selectedReminder { model.delete(entry.reminder) }
                }
                .disabled(isInactive || !canEditSelection)
            }
        }

        private var isEditing: Bool { model.editorRequest != nil || model.reminders.form != nil }
        private var isInactive: Bool { window == nil || isEditing }
        private var canEditSelection: Bool {
            model.selectedOccurrence?.canEdit ?? model.selectedReminder?.reminder.canEdit ?? false
        }
        private var isSelectionCompleted: Bool {
            model.selectedReminder.map { model.reminders.isCompleted($0.reminder) } ?? false
        }

        private func isShowing(_ mode: ViewMode) -> Binding<Bool> {
            Binding {
                model.viewMode == mode
            } set: { _ in
                model.setViewMode(mode)
            }
        }

        private func shortcut(for mode: ViewMode) -> KeyboardShortcut {
            switch mode {
            case .day: KeyboardShortcut("1")
            case .week: KeyboardShortcut("2")
            case .month: KeyboardShortcut("3")
            }
        }
    }
#endif
