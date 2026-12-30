import DazeFFI

/// Commands on calendars that the sidebar offers directly. The rest are in settings.
extension AppModel {
    func setVisible(_ visible: Bool, calendarID: String) {
        Task {
            await perform(.changeCalendar) {
                try $0.updateCalendar(
                    calendarId: calendarID,
                    patch: CalendarPatch(name: nil, color: nil, visible: visible))
            }
        }
    }

    func refreshCalendar(id: String) {
        Task {
            do {
                try await engine.runAsync { try await $0.refreshCalendar(calendarId: id) }
            } catch {
                notice = UserNotice(error, during: .refreshCalendar)
            }
        }
    }
}
