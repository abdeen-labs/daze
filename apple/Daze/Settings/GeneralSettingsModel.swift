import DazeFFI
import Foundation

/// The general page's settings that the engine keeps.
@Observable
final class GeneralSettingsModel {
    /// The engine accepts 1 minute to 24 hours.
    nonisolated static let eventLengths: [UInt32] = [15, 20, 30, 45, 60, 90, 120, 180, 240]

    /// Nil until the settings have loaded.
    let settings = OptimisticValue<AppSettings?>(nil)
    @ObservationIgnored private let commands: SettingsCommands

    init(commands: SettingsCommands) {
        self.commands = commands
    }

    func load() async {
        if let loaded = await commands.perform(.loadSettings, { try $0.appSettings() }) {
            settings.receive(loaded)
        }
    }

    func setDefaultCalendar(_ id: String) async {
        guard var changed = settings.value else { return }
        changed.defaultCalendarId = id
        changed.defaultCalendarIsChosen = true
        await settings.change(to: changed) {
            await commands.perform(.changeSettings) {
                try $0.setDefaultCalendar(calendarId: id)
            } != nil
        }
    }

    func setEventMinutes(_ minutes: UInt32) async {
        guard var changed = settings.value else { return }
        changed.defaultEventMinutes = minutes
        await settings.change(to: changed) {
            await commands.perform(.changeSettings) {
                try $0.setDefaultEventMinutes(minutes: minutes)
            } != nil
        }
    }

    /// The calendars that can be the default.
    static func choices(from calendars: [CalendarView]) -> [CalendarView] {
        calendars.filter(\.capabilities.editEvents)
    }

    /// The lengths to offer, with the current one among them whatever it is.
    static func lengths(including current: UInt32) -> [UInt32] {
        eventLengths.contains(current) ? eventLengths : (eventLengths + [current]).sorted()
    }
}
