import DazeFFI
import Foundation
import SwiftUI

/// iOS navigation state and presentation coordinator. Drives `AppModel`'s loaded day range and
/// persists the view mode across launches. Every launch opens on today.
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
    /// Share of the month view's height taken by its grid. Below 1, the selected day's events are
    /// listed under the grid.
    var monthGridShare: CGFloat = 1
    /// Loaded day range for agenda view.
    private(set) var agendaDays: Range<Day>
    /// Anchor day last navigated to in agenda view; always shown even when empty.
    private(set) var agendaAnchor: Day
    /// Visible day range in agenda view, updated from scrolling or navigation.
    private var listedDays: Range<Day>
    /// Incremented when views should scroll back to the anchor day or current time.
    private(set) var revealRequests = 0
    /// Most recent calendar navigation motion, driving page and zoom transitions.
    let travel = Travel()
    /// Navigation motion for the weekly header strip above day view (one page per week).
    let weekTravel = Travel()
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
        let today = model.clock.today
        position = PhonePosition(mode: mode, day: today)
        monthTop = MonthScroll.top(for: today, in: model.clock.context)
        agendaDays = Self.agendaDays(around: today)
        agendaAnchor = today
        listedDays = today..<today + 1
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
        center.y *= monthGridShare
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
        guard position.mode.showsGrid else { return }
        let context = model.clock.context
        func turn(_ travel: Travel, from old: Day, to new: Day) {
            if old != new { travel.turnPage(by: old < new ? 1 : -1) }
        }
        turn(
            travel, from: old.page(in: context).lowerBound,
            to: position.page(in: context).lowerBound)
        if position.mode == .day {
            turn(
                weekTravel, from: context.startOfWeek(containing: old.day),
                to: context.startOfWeek(containing: position.day))
        }
    }

    func goToToday() {
        go(to: model.clock.today)
    }

    /// Updates month scroll position when the top visible week changes, moving to today or the
    /// month's first visible day when crossing into a new month.
    func scrolled(to top: Day) {
        guard top != monthTop else { return }
        monthTop = top
        if position.day.firstOfMonth == MonthScroll.month(at: top) { return load() }
        position.day = MonthScroll.focus(at: top, today: model.clock.today)
        model.selectedOccurrenceID = nil
        moved()
    }

    /// Updates `listedDays` and the active day from the visible range during agenda scrolling.
    func listed(_ days: ClosedRange<Day>) {
        guard position.mode == .agenda else { return }
        listedDays = days.lowerBound..<days.upperBound + 1
        guard position.day != days.lowerBound else { return }
        position.day = days.lowerBound
        moved()
    }

    /// Selects a day in month view, and scrolls to its month if that is not the one shown.
    func select(_ day: Day) {
        guard day.firstOfMonth == MonthScroll.month(at: monthTop) else { return go(to: day) }
        position.day = day
        model.selectedOccurrenceID = nil
        moved()
    }

    /// Switches to single-day view for `day`.
    func openDay(_ day: Day) {
        let isInDayView = position.mode == .day
        zoom(to: .day, around: day)
        go(to: day, turnsPage: isInDayView)
    }

    /// Advances or rewinds by whole pages after a horizontal swipe.
    func turn(by pages: Int) { move(to: position.turned(by: pages).day) }

    /// Moves to another page without scrolling back to the current time.
    func move(to day: Day) {
        guard day != position.day else { return }
        let old = position
        // Change the day and the page in one transaction. Apart, SwiftUI draws the state between them,
        // where every page shows the wrong days, and so lays out all of them twice.
        Theme.Motion.run(Theme.Motion.page) {
            position.day = day
            turnPage(from: old)
        }
        model.selectedOccurrenceID = nil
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

    /// Extends the agenda range backward until `agendaReach` consecutive empty days are reached.
    func showEarlierEvents() {
        let first = model.occurrences.first.map { model.clock.context.day(atMs: $0.startMs) }
        guard agendaDays.lowerBound > min(first ?? agendaAnchor, agendaAnchor) - Self.agendaReach
        else { return }
        agendaDays = agendaDays.lowerBound - Self.agendaStep..<agendaDays.upperBound
        load()
    }

    /// Extends the agenda range forward until `agendaReach` consecutive empty days are reached.
    func showLaterEvents() {
        let last = model.occurrences.last.map { model.clock.context.day(atMs: $0.startMs) }
        guard agendaDays.upperBound < max(last ?? agendaAnchor, agendaAnchor) + Self.agendaReach
        else { return }
        agendaDays = agendaDays.lowerBound..<agendaDays.upperBound + Self.agendaStep
        load()
    }

    /// Aligns month or agenda scroll state to the current day.
    private func arrange() {
        let day = position.day
        switch position.mode {
        case .month: monthTop = MonthScroll.top(for: day, in: model.clock.context)
        case .agenda:
            agendaAnchor = day
            listedDays = day..<day + 1
            if !agendaDays.contains(day) || !model.loadedDays.contains(day) {
                agendaDays = Self.agendaDays(around: day)
            }
        case .day, .week: break
        }
    }

    private func moved() {
        // Navigating elsewhere cancels any pending notification lookup.
        search?.cancel()
        defaults.set(position.mode.rawValue, forKey: Self.modeKey)
        load()
    }

    private func load() {
        let days =
            switch position.mode {
            case .month: MonthScroll.daysToLoad(
                around: MonthScroll.visibleDays(from: monthTop), loaded: model.loadedDays)
            case .agenda: agendaDays
            case .day, .week: position.daysToLoad(
                in: model.clock.context, loaded: model.loadedDays)
            }
        model.show(days, around: position.day)
    }

    private static func agendaDays(around day: Day) -> Range<Day> {
        day - agendaStep / 2..<day + agendaStep
    }

    private static let agendaStep = 120
    private static let agendaReach = 730
    private static let modeKey = "PhoneViewMode"

    // MARK: Visible range

    var visibleDays: Range<Day> {
        switch position.mode {
        case .month: MonthScroll.visibleDays(from: monthTop)
        case .agenda: listedDays
        case .day, .week: position.page(in: model.clock.context)
        }
    }

    var showsToday: Bool { visibleDays.contains(model.clock.today) }

    /// Default day for a new event: the day listed under the month, or else today if visible, the
    /// focused month day in month view, or the active day.
    var dayForNewEvent: Day {
        if position.mode == .month, monthGridShare < 1 { return position.day }
        if showsToday { return model.clock.today }
        return position.mode == .month
            ? MonthScroll.focus(at: monthTop, today: model.clock.today) : position.day
    }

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
        model.createEvent(on: dayForNewEvent)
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
