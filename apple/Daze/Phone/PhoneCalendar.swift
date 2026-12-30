import DazeFFI
import Foundation

/// Where the iPhone app is, and the steps that move it. It tells `AppModel` which days to
/// load, and remembers the view and the day for the next launch.
@Observable
final class PhoneCalendar {
    /// What is in front of the calendar, besides an event and the editor.
    enum Sheet {
        case search, calendars, addCalendar, settings
    }

    let model: AppModel
    private(set) var position: PhonePosition
    /// Days the agenda lists.
    private(set) var agendaDays: Range<Day>
    /// Goes up whenever a view should bring its day, or now, into view.
    private(set) var revealRequests = 0
    var sheet: Sheet?
    /// The event on the card. Commands that ask something close it, as they do every popover.
    var openEvent: OccurrenceView? { model.openCard }

    @ObservationIgnored private let defaults: UserDefaults
    /// Waits for the event of a tapped notification.
    @ObservationIgnored private var search: Task<Void, Never>?

    init(model: AppModel, defaults: UserDefaults = .standard) {
        self.model = model
        self.defaults = defaults
        let mode = defaults.string(forKey: Self.modeKey).flatMap(PhoneViewMode.init) ?? .month
        let day = (defaults.object(forKey: Self.dayKey) as? Int).map(Day.init(number:))
        position = PhonePosition(mode: mode, day: day ?? model.clock.today)
        agendaDays = Self.agendaDays(from: day ?? model.clock.today)
    }

    /// Loads what the view needs. Until this is called the model loads the Mac's period.
    func start() {
        load()
    }

    // MARK: Moving

    func setMode(_ mode: PhoneViewMode) {
        guard mode != position.mode else { return }
        position.mode = mode
        if mode == .agenda { agendaDays = Self.agendaDays(from: position.day) }
        moved()
    }

    /// Goes to a day in the current view.
    func go(to day: Day) {
        position.day = day
        if position.mode == .agenda { agendaDays = Self.agendaDays(from: day) }
        revealRequests += 1
        moved()
    }

    func goToToday() {
        go(to: model.clock.today)
    }

    /// Selects a day in the month without moving anything.
    func select(_ day: Day) {
        guard day != position.day else { return }
        position.day = day
        moved()
    }

    /// Opens one day on its own.
    func openDay(_ day: Day) {
        position.mode = .day
        go(to: day)
    }

    /// A swipe came to rest on the page that starts on `first`.
    func turned(to first: Day) {
        let turned = position.turned(to: first, today: model.clock.today, in: model.clock.context)
        guard turned != position else { return }
        position = turned
        model.selectedOccurrenceID = nil
        moved()
    }

    func setWide(_ isWide: Bool) {
        guard isWide != position.isWide else { return }
        position.isWide = isWide
        moved()
    }

    /// Midnight passed, or the zone changed. Someone who was looking at today still is.
    func todayChanged(from old: Day, to new: Day) {
        guard position.day == old else { return }
        go(to: new)
    }

    /// The time zone, locale, or first weekday changed.
    func datesChanged() {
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

    private func moved() {
        // Navigating elsewhere cancels any pending notification lookup.
        search?.cancel()
        defaults.set(position.mode.rawValue, forKey: Self.modeKey)
        // With no day stored, the next launch opens on whatever is today then.
        if position.day == model.clock.today {
            defaults.removeObject(forKey: Self.dayKey)
        } else {
            defaults.set(position.day.number, forKey: Self.dayKey)
        }
        load()
    }

    private func load() {
        let days =
            position.mode == .agenda
            ? agendaDays : position.daysToLoad(in: model.clock.context)
        model.show(days, around: position.day)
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
        sheet = nil
        model.openCard = occurrence
    }

    /// Goes to an event that isn't on screen, such as one that was searched for, and opens it.
    func show(_ occurrence: OccurrenceView) {
        go(to: occurrence.days(in: model.clock.context).lowerBound)
        open(occurrence)
    }

    /// Opens a page of the settings.
    func openSettings(_ destination: SettingsDestination = .general) {
        model.openCard = nil
        if destination == .addCalendar {
            sheet = .addCalendar
        } else {
            model.settingsDestination = destination
            sheet = .settings
        }
    }

    /// Goes to the day of an alert whose notification was tapped, and opens its event. The
    /// server's alert can be here before the event, which then comes with a sync. If it doesn't
    /// come, or its calendar is hidden, the day is all there is to show.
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

    func closeEvent() {
        model.openCard = nil
    }

    func createEvent() {
        model.createEvent(
            on: position.dayForNewEvent(today: model.clock.today, in: model.clock.context))
    }

    /// Events were loaded again. Details that are open follow their event, and close when it
    /// is gone.
    func eventsReloaded() {
        guard let openEvent else { return }
        model.openCard = Self.current(openEvent, in: model.occurrences)
    }

    /// The same event after a change. An edit can give an occurrence another ID, so an event
    /// that doesn't repeat is also found by its event's. Another occurrence of a series is
    /// never the same event.
    static func current(
        _ shown: OccurrenceView, in occurrences: [OccurrenceView]
    ) -> OccurrenceView? {
        occurrences.first { $0.id == shown.id }
            ?? occurrences.first {
                $0.eventId == shown.eventId && ($0.key == shown.key || !shown.isRecurring)
            }
    }
}
