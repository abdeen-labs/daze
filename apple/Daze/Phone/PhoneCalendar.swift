import DazeFFI
import Foundation
import SwiftUI

/// iOS navigation state and presentation coordinator. Drives `AppModel`'s loaded day range and
/// persists view mode and selected day across launches.
@Observable
final class PhoneCalendar {
    /// Active non-event modal sheet.
    enum Sheet {
        case search, calendars, addCalendar, settings
    }

    let model: AppModel
    private(set) var position: PhonePosition
    /// First day of the topmost visible week row in month view.
    private(set) var monthTop: Day
    /// Loaded day range for agenda view.
    private(set) var agendaDays: Range<Day>
    /// Incremented when views should scroll back to the anchor day or current time.
    private(set) var revealRequests = 0
    /// Most recent calendar navigation motion, driving page and zoom transitions.
    let travel = Travel()
    var sheet: Sheet?
    /// Currently presented event detail sheet; dismissed automatically by prompt-producing commands.
    var openEvent: OccurrenceView? { model.openCard }

    @ObservationIgnored private let defaults: UserDefaults
    /// Polling task waiting for a push-notified event to finish syncing.
    @ObservationIgnored private var search: Task<Void, Never>?

    init(model: AppModel, defaults: UserDefaults = .standard) {
        self.model = model
        self.defaults = defaults
        let mode = defaults.string(forKey: Self.modeKey).flatMap(PhoneViewMode.init) ?? .month
        let day = (defaults.object(forKey: Self.dayKey) as? Int).map(Day.init(number:))
        position = PhonePosition(mode: mode, day: day ?? model.clock.today)
        monthTop = MonthScroll.top(for: day ?? model.clock.today, in: model.clock.context)
        agendaDays = Self.agendaDays(from: day ?? model.clock.today)
    }

    /// Initializes `AppModel`'s paged day range for iOS.
    func start() {
        load()
    }

    // MARK: Moving

    func setMode(_ mode: PhoneViewMode) {
        guard mode != position.mode else { return }
        zoom(to: mode, around: position.day)
        arrange()
        moved()
    }

    private func zoom(to mode: PhoneViewMode, around day: Day) {
        let old = position.mode
        guard mode != old else { return }
        position.mode = mode
        guard mode == .month || old == .month else {
            return travel.zoom(in: mode.reach < old.reach, at: .center)
        }
        let context = model.clock.context
        let top = old == .month ? monthTop : MonthScroll.top(for: day, in: context)
        var center = MonthScroll.center(of: day, inWeekOf: day, from: top)
        // On compact screens, the month occupies the top half above the selected day's event list.
        if !position.isWide { center.y /= 2 }
        travel.zoom(in: old == .month, at: center)
    }

    /// Navigates to `day` within the current view mode.
    func go(to day: Day) { go(to: day, turnsPage: true) }

    private func go(to day: Day, turnsPage: Bool) {
        let old = position
        position.day = day
        if turnsPage { turnPage(from: old) }
        arrange()
        revealRequests += 1
        moved()
    }

    /// Triggers a page-turn transition from `old` to the current position.
    private func turnPage(from old: PhonePosition) {
        guard let columnCount = position.columnCount else { return }
        let context = model.clock.context
        let distance = old.page(in: context).lowerBound
            .distance(to: position.page(in: context).lowerBound)
        guard distance != 0 else { return }
        // In single-day view, the adjacent day is already peeking on screen; advancing by two
        // pages when jumping farther lets the peeking day slide out cleanly instead of morphing
        // into the target.
        let isFar = columnCount == 1 && abs(distance) > 1
        travel.turnPage(by: distance.signum() * (isFar ? 2 : 1))
    }

    func goToToday() {
        go(to: model.clock.today)
    }

    /// Updates the selected day in month view without triggering a scroll reveal.
    func select(_ day: Day) {
        guard day != position.day else { return }
        position.day = day
        moved()
    }

    /// Updates month scroll position when the top visible week changes, selecting today or the
    /// month's first visible day when crossing into a new month.
    func scrolled(to top: Day) {
        guard top != monthTop else { return }
        monthTop = top
        if position.day.firstOfMonth == MonthScroll.month(at: top) { return load() }
        position.day = MonthScroll.focus(at: top, today: model.clock.today)
        model.selectedOccurrenceID = nil
        moved()
    }

    /// Switches to single-day view for `day`.
    func openDay(_ day: Day) {
        let isInDayView = position.mode == .day
        zoom(to: .day, around: day)
        go(to: day, turnsPage: isInDayView)
    }

    /// Advances or rewinds by whole pages (used after a horizontal swipe or peeking-day tap).
    func turn(by pages: Int) {
        let old = position
        position = position.turned(by: pages)
        Theme.Motion.run(Theme.Motion.page) { turnPage(from: old) }
        model.selectedOccurrenceID = nil
        moved()
    }

    func setWide(_ isWide: Bool) {
        guard isWide != position.isWide else { return }
        position.isWide = isWide
        if position.mode == .month { arrange() }
        moved()
    }

    /// Advances the anchor day across midnight or time-zone changes if the user was viewing today.
    func todayChanged(from old: Day, to new: Day) {
        guard position.day == old else { return }
        go(to: new)
    }

    /// Reloads visible ranges after calendar or time-zone setting changes.
    func datesChanged() {
        if position.mode == .month { arrange() }
        load()
    }

    func showEarlierEvents() {
        agendaDays = agendaDays.lowerBound - Self.agendaStep..<agendaDays.upperBound
        load()
    }

    func showLaterEvents() {
        agendaDays = agendaDays.lowerBound..<agendaDays.upperBound + Self.agendaStep
        load()
    }

    /// Aligns month or agenda scroll state to the current day.
    private func arrange() {
        switch position.mode {
        case .month: monthTop = MonthScroll.top(for: position.day, in: model.clock.context)
        case .agenda: agendaDays = Self.agendaDays(from: position.day)
        case .day, .days: break
        }
    }

    private func moved() {
        // Navigating elsewhere cancels any pending notification lookup.
        search?.cancel()
        defaults.set(position.mode.rawValue, forKey: Self.modeKey)
        // Clear stored day when on today so the next launch opens on the current day.
        if position.day == model.clock.today {
            defaults.removeObject(forKey: Self.dayKey)
        } else {
            defaults.set(position.day.number, forKey: Self.dayKey)
        }
        load()
    }

    private func load() {
        let days =
            switch position.mode {
            case .month: MonthScroll.daysToLoad(
                around: MonthScroll.visibleDays(from: monthTop), loaded: model.loadedDays)
            case .agenda: agendaDays
            case .day, .days: daysForGrid
            }
        model.show(days, around: position.day)
    }

    /// Reuses the previously loaded range when it already covers the target days so outgoing
    /// views do not lose their events mid-transition.
    private var daysForGrid: Range<Day> {
        let days = position.daysToLoad(in: model.clock.context)
        let loaded = model.loadedDays
        return loaded.lowerBound <= days.lowerBound && loaded.upperBound >= days.upperBound
            ? loaded : days
    }

    private static func agendaDays(from day: Day) -> Range<Day> {
        day..<day + agendaStep
    }

    private static let agendaStep = 120
    private static let modeKey = "PhoneViewMode"
    private static let dayKey = "PhoneDay"

    // MARK: Events

    func open(_ occurrence: OccurrenceView) {
        search?.cancel()
        model.selectedOccurrenceID = nil
        model.reminders.openCard = nil
        sheet = nil
        model.openCard = occurrence
    }

    /// Navigates to an occurrence's start day and opens its detail sheet.
    func show(_ occurrence: OccurrenceView) {
        go(to: occurrence.days(in: model.clock.context).lowerBound)
        open(occurrence)
    }

    /// Presents settings at `destination` (or the standalone add-calendar sheet).
    func openSettings(_ destination: SettingsDestination = .general) {
        closeEvent()
        if destination == .addCalendar {
            sheet = .addCalendar
        } else {
            model.settingsDestination = destination
            sheet = .settings
        }
    }

    /// Navigates to a tapped notification's day and polls up to `patience` for its synced
    /// occurrence to appear before opening it.
    func show(_ alert: PushedAlertView, for patience: Duration = .seconds(10)) {
        let day =
            switch alert.time {
            case .timed(let startMs, _): model.clock.context.day(atMs: startMs)
            case .allDay(let dates): Day(dates.start)
            }
        closeEvent()
        go(to: day)
        search = Task { [model] in
            let deadline = ContinuousClock.now + patience
            while !Task.isCancelled, ContinuousClock.now < deadline {
                if model.phase == .ready, position.day == day,
                    let event = try? await model.sync.alertedEvent(alert.id),
                    let found = model.occurrences.first(where: {
                        $0.eventId == event.eventId && $0.key == event.key
                    }), !Task.isCancelled
                {
                    open(found)
                    return
                }
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
    }

    /// Dismisses the active event or reminder detail card.
    func closeEvent() {
        model.openCard = nil
        model.reminders.openCard = nil
    }

    func createEvent() {
        model.createEvent(
            on: position.dayForNewEvent(today: model.clock.today, in: model.clock.context))
    }

    /// Reconciles the open detail sheet after an occurrence reload, closing it if deleted.
    func eventsReloaded() {
        guard let openEvent else { return }
        model.openCard = Self.current(openEvent, in: model.occurrences)
    }

    /// Matches a previously open occurrence after reload by ID, or by `eventId` for non-recurring
    /// events (which may change occurrence ID on edit).
    static func current(
        _ shown: OccurrenceView, in occurrences: [OccurrenceView]
    ) -> OccurrenceView? {
        occurrences.first { $0.id == shown.id }
            ?? occurrences.first {
                $0.eventId == shown.eventId && ($0.key == shown.key || !shown.isRecurring)
            }
    }
}
