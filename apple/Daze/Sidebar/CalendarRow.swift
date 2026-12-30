#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// A calendar in the sidebar: a swatch in its color that shows or hides it.
    struct CalendarRow: View {
        @Environment(AppModel.self) private var model
        @Environment(\.openSettings) private var openSettings

        let calendar: CalendarView

        var body: some View {
            let rights = model.google.rights(to: calendar)
            HStack(spacing: 6) {
                Toggle(isOn: isVisible) {
                    Text(calendar.name)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
                .toggleStyle(CalendarSwatchToggleStyle(hex: calendar.color))
                Spacer(minLength: 0)
                if let error {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(.yellow)
                        .help(Text("Couldn’t refresh: \(error)"))
                        .accessibilityLabel(Text("Couldn’t refresh: \(error)"))
                }
            }
            .contextMenu { menu(rights) }
        }

        /// Google's accounts say in their heading that signing in is what's needed.
        private var error: String? {
            if let error = calendar.link?.lastError { return error }
            let account = model.google.account(ofCalendar: calendar.id)
            guard account?.needsSignIn == false else { return nil }
            return model.google.status(ofCalendar: calendar.id)?.lastError
                .map(GoogleSentence.shown)
        }

        private var isVisible: Binding<Bool> {
            Binding {
                calendar.visible
            } set: {
                model.setVisible($0, calendarID: calendar.id)
            }
        }

        @ViewBuilder private func menu(_ rights: CalendarRights) -> some View {
            if calendar.source == .link || calendar.source == .google {
                Button("Refresh Now") { model.refreshCalendar(id: calendar.id) }
                Divider()
            }
            if rights.canRename || rights.canRecolor {
                Button("Edit Name and Color…", action: openInSettings)
            }
            if rights.sharing != .unavailable {
                Button("Sharing…", action: openInSettings)
            }
            Button("Alerts…", action: openInSettings)
            if let removal = rights.removal {
                Divider()
                Button(
                    removal == .unsubscribe ? "Unsubscribe…" : "Delete…", role: .destructive,
                    action: openInSettings)
            }
        }

        private func openInSettings() {
            model.settingsDestination = .calendars(id: calendar.id)
            openSettings()
        }
    }
#endif
