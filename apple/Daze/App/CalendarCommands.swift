#if os(macOS)
    import DazeFFI
    import SwiftUI

    extension FocusedValues {
        /// The model, while the main window is the key window. Commands that act on what it
        /// shows are disabled when it is nil, so they can't fire while someone types in
        /// settings.
        @Entry var calendarWindow: AppModel?
    }

    /// The menu bar's calendar commands. Return, Delete, Tab and the plain arrow keys aren't
    /// here: as menu shortcuts they would be taken from text fields. The month view handles
    /// them while it has the focus.
    struct CalendarCommands: Commands {
        @FocusedValue(\.calendarWindow) private var window
        @Environment(\.openWindow) private var openWindow

        let model: AppModel

        var body: some Commands {
            CommandGroup(replacing: .newItem) {
                Button("New Event") {
                    openWindow(id: MainWindow.id)
                    model.createEvent()
                }
                .keyboardShortcut("n")
                .disabled(isEditing)
            }

            CommandGroup(before: .sidebar) {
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
                Button("Open") { model.openSelectedEvent() }
                    .disabled(isInactive || model.selectedOccurrence == nil)
                Button("Edit…") {
                    if let occurrence = model.selectedOccurrence { model.edit(occurrence) }
                }
                .keyboardShortcut("e")
                .disabled(isInactive || !canEditSelection)
                Divider()
                Button("Delete…") {
                    if let occurrence = model.selectedOccurrence { model.delete(occurrence) }
                }
                .disabled(isInactive || !canEditSelection)
            }
        }

        private var isEditing: Bool { model.editorRequest != nil }
        private var isInactive: Bool { window == nil || isEditing }
        private var canEditSelection: Bool { model.selectedOccurrence?.canEdit ?? false }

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
