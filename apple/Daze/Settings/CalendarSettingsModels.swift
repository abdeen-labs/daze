import DazeFFI
import Foundation

nonisolated extension CalendarView {
    /// Whether settings offers “Refresh Now”.
    var canRefresh: Bool { source == .link }

    /// Applies user-edited fields without altering engine-managed metadata.
    fileprivate func with(_ patch: CalendarPatch) -> CalendarView {
        var changed = self
        if let name = patch.name { changed.name = name }
        if let color = patch.color { changed.color = color }
        if let visible = patch.visible { changed.visible = visible }
        if let muted = patch.muted { changed.muted = muted }
        return changed
    }
}

/// The calendars page: the order of the list, and deleting.
@Observable
final class CalendarListModel {
    /// Every calendar's ID, in sidebar order.
    let order: OptimisticValue<[String]>
    @ObservationIgnored private let commands: SettingsCommands

    init(calendars: [CalendarView], commands: SettingsCommands) {
        order = OptimisticValue(calendars.map(\.id))
        self.commands = commands
    }

    /// The calendars in the order to show, by group.
    func groups(of calendars: [CalendarView]) -> [CalendarGroup] {
        let places = Dictionary(
            uniqueKeysWithValues: order.value.enumerated().map { ($1, $0) })
        let sorted = calendars.enumerated().sorted {
            (places[$0.element.id] ?? .max, $0.offset) < (places[$1.element.id] ?? .max, $1.offset)
        }
        return CalendarGroup.groups(of: sorted.map(\.element))
    }

    /// Puts one group's calendars in a new order.
    func reorder(_ group: [String]) async {
        let ids = ListOrder.applying(group, to: order.value)
        await order.change(to: ids) {
            await commands.perform(.changeCalendar) { try $0.reorderCalendars(calendarIds: ids) }
                != nil
        }
    }

    func delete(_ calendar: CalendarView) async {
        guard calendar.capabilities.deleteCalendar else { return }
        let id = calendar.id
        _ = await commands.perform(.deleteCalendar) { try $0.deleteCalendar(calendarId: id) }
    }
}

/// One calendar's details. Every change the calendar doesn't allow is ignored; the page
/// hides or disables the control as well.
@Observable
final class CalendarDetailModel {
    let calendar: OptimisticValue<CalendarView>
    /// In-progress name draft, saved on blur or submit.
    var nameDraft: String
    private(set) var isRefreshing = false
    /// Why “Refresh Now” failed, until the calendar reports a reason itself.
    private(set) var refreshFailure: String?
    @ObservationIgnored private let commands: SettingsCommands

    init(calendar: CalendarView, commands: SettingsCommands) {
        self.calendar = OptimisticValue(calendar)
        nameDraft = calendar.name
        self.commands = commands
    }

    /// Takes the engine's current version, keeping a name that is being typed.
    func receive(_ updated: CalendarView) {
        let isTyping = nameDraft != calendar.value.name
        calendar.receive(updated)
        if !isTyping { nameDraft = calendar.value.name }
        if updated.link?.lastError != nil { refreshFailure = nil }
    }

    // MARK: Name, color, visibility

    func commitName() async {
        let name = nameDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, name != calendar.value.name else {
            nameDraft = calendar.value.name
            return
        }
        nameDraft = name
        if await !update(CalendarPatch(name: name, color: nil, visible: nil, muted: nil)) {
            nameDraft = calendar.value.name
        }
    }

    func setColor(_ hex: String) async {
        await update(CalendarPatch(name: nil, color: hex, visible: nil, muted: nil))
    }

    func setVisible(_ visible: Bool) async {
        await update(CalendarPatch(name: nil, color: nil, visible: visible, muted: nil))
    }

    /// Turns every alert for the calendar's events off, or back on as they were.
    func setMuted(_ muted: Bool) async {
        await update(CalendarPatch(name: nil, color: nil, visible: nil, muted: muted))
    }

    @discardableResult
    private func update(_ patch: CalendarPatch) async -> Bool {
        let current = calendar.value
        guard current.capabilities.editCalendar || (patch.name == nil && patch.color == nil)
        else { return false }
        let id = current.id
        return await calendar.change(to: current.with(patch)) {
            await commands.perform(.changeCalendar) {
                try $0.updateCalendar(calendarId: id, patch: patch)
            } != nil
        }
    }

    // MARK: Alerts

    /// Gives the calendar alerts of its own, starting from the app's, or takes them away.
    func setUsesOwnAlerts(_ own: Bool, appDefaults: AlertDefaultsView) async {
        guard own != (calendar.value.defaultAlerts != nil) else { return }
        await setAlerts(own ? appDefaults : nil)
    }

    func setTimedAlerts(_ alerts: [AlertSpecView]) async {
        guard var defaults = calendar.value.defaultAlerts else { return }
        defaults.timed = alerts
        await setAlerts(defaults)
    }

    func setAllDayAlerts(_ alerts: [AlertSpecView]) async {
        guard var defaults = calendar.value.defaultAlerts else { return }
        defaults.allDay = alerts
        await setAlerts(defaults)
    }

    private func setAlerts(_ defaults: AlertDefaultsView?) async {
        var changed = calendar.value
        changed.defaultAlerts = defaults
        let id = changed.id
        await calendar.change(to: changed) {
            await commands.perform(.changeAlerts) {
                try $0.setCalendarDefaultAlerts(calendarId: id, defaults: defaults)
            } != nil
        }
    }

    // MARK: Refreshing

    func refresh() async {
        guard calendar.value.canRefresh, !isRefreshing else { return }
        isRefreshing = true
        defer { isRefreshing = false }
        refreshFailure = nil
        let id = calendar.value.id
        do {
            try await commands.engine.runAsync { try await $0.refreshCalendar(calendarId: id) }
        } catch {
            refreshFailure = LinkFailure.message(for: error, during: .refreshCalendar)
        }
    }

    /// Why the calendar couldn't be refreshed last time, in plain words.
    var linkProblem: String? {
        refreshFailure ?? calendar.value.link?.lastError
    }
}
