import DazeFFI
import Foundation
import SwiftUI

/// The app's state and the commands that change it. One instance lives as long as the app
/// and reaches every view through the environment.
///
/// The engine is the source of truth. Commands call it and return; the engine then reports
/// a `ChangeSet`, and `reload(_:)` is the only thing that replaces `calendars` and
/// `occurrences`.
@Observable
final class AppModel {
    enum Phase: Equatable {
        case starting
        case ready
        /// The database couldn't be opened. `start()` tries again.
        case failed(UserNotice)
    }

    let engine: EngineClient
    let clock: SystemClock
    let alerts: AlertScheduler
    let iCloud: ICloudConnection
    let google: GoogleAccounts
    let sync: SyncModel
    /// The iPhone's alerts. Nil on the Mac, which plans its own in `alerts`.
    let pushes: PushedAlerts?
    let appearance: AppearanceSettings
    /// Asks which occurrences a change applies to, in the main window. A sheet needs its
    /// own; see `EditScopePrompter`.
    let scopePrompter = EditScopePrompter()

    private(set) var phase = Phase.starting

    // MARK: What the engine reports

    /// Every calendar, in sidebar order.
    private(set) var calendars: [CalendarView] = []
    /// Everything in `visibleDays`, sorted by start.
    private(set) var occurrences: [OccurrenceView] = []
    /// Everything today, for the agenda, whatever days the calendar shows.
    private(set) var todaysOccurrences: [OccurrenceView] = []
    /// Incremented whenever alert rules, defaults, or pending alerts may have changed.
    private(set) var alertsRevision = 0
    /// Incremented whenever `appSettings` may have changed.
    private(set) var settingsRevision = 0

    // MARK: What the window shows

    /// The day the visible period is built around.
    private(set) var focusedDay: Day
    private(set) var viewMode: ViewMode
    /// The days that make up the current period (the month itself, without its neighbors).
    private(set) var periodDays: Range<Day>
    /// The days on screen. Occurrences are loaded for exactly these.
    private(set) var visibleDays: Range<Day>

    /// Incremented each time the user navigates to today so time grids scroll to now
    /// even when today is already visible.
    private(set) var todayRequests = 0

    /// The day the keyboard and new events use.
    var selectedDay: Day?
    /// The selected event's `OccurrenceView.id`.
    var selectedOccurrenceID: String?
    /// The event whose detail popover is open, and where it hangs from.
    var openDetail: DetailPresentation?
    /// The event that is open on the iPhone's card.
    var openCard: OccurrenceView?
    /// The day whose "+N more" list is open.
    var openDayList: Day?
    /// Set to show the event editor.
    var editorRequest: EditorRequest? {
        didSet {
            // Made once, so a reload in the background doesn't disturb what is being typed.
            editorForm = editorRequest.map {
                EventForm(
                    draft: $0.draft, existing: $0.existing, isRecurring: $0.isRecurring,
                    calendars: calendars, context: clock.context)
            }
        }
    }
    /// Asks whether to throw away what was typed in the editor.
    var asksToDiscard = false
    /// What the editor holds, which the calendar shows in place.
    private(set) var editorForm: EventForm?
    /// The editor is a large panel in front of the calendar instead of a card beside the event.
    var editorIsLarge: Bool {
        didSet { defaults.set(editorIsLarge, forKey: Self.largeEditorKey) }
    }
    /// The agenda is at the side of the Mac's window.
    var showsAgenda: Bool { didSet { defaults.set(!showsAgenda, forKey: Self.hiddenAgendaKey) } }
    var showsSearch = false
    /// Which settings page to show the next time the settings window opens. The iPhone's
    /// settings go to it at once and set it back to `.general`.
    var settingsDestination = SettingsDestination.general
    /// Current error notice presented to the user.
    var notice: UserNotice?

    @ObservationIgnored private let relay = EngineChangeRelay()
    @ObservationIgnored private let defaults: UserDefaults
    /// Waits to see whether a click is the first half of a double-click.
    @ObservationIgnored var pendingClick: Task<Void, Never>?
    @ObservationIgnored private var background: [Task<Void, Never>] = []
    /// Set where pages decide what is loaded, instead of `viewMode`; see `show(_:around:)`.
    @ObservationIgnored private var pagedDays: Range<Day>?

    init(
        engine: EngineClient, clock: SystemClock = SystemClock(), defaults: UserDefaults = .standard,
        alerts: AlertScheduler? = nil, iCloud: ICloudConnection? = nil,
        google: GoogleAccounts? = nil, sync: SyncModel? = nil, pushes: PushedAlerts? = nil
    ) {
        self.engine = engine
        self.clock = clock
        self.defaults = defaults
        self.alerts = alerts ?? AlertScheduler(engine: engine)
        self.iCloud = iCloud ?? ICloudConnection(bridge: nil)
        self.google = google ?? GoogleAccounts(clientID: nil)
        self.sync = sync ?? SyncModel()
        self.pushes = pushes
        appearance = AppearanceSettings(defaults: defaults)
        editorIsLarge = defaults.bool(forKey: Self.largeEditorKey)
        showsAgenda = !defaults.bool(forKey: Self.hiddenAgendaKey)
        let mode = defaults.string(forKey: Self.viewModeKey).flatMap(ViewMode.init) ?? .month
        viewMode = mode
        focusedDay = clock.today
        periodDays = mode.period(containing: clock.today, in: clock.context)
        visibleDays = mode.visibleDays(containing: clock.today, in: clock.context)
        self.sync.onAlertsDismissed = { [alerts = self.alerts] in
            alerts.withdraw($0)
            pushes?.withdraw($0)
        }
        pushes?.onFailure = { [weak self] in self?.notice = $0 }
    }

    isolated deinit {
        background.forEach { $0.cancel() }
    }

    // MARK: Starting

    /// Opens the engine, loads initial data, and starts background tasks. Safe to call again
    /// after a failure; no-op once running.
    func start() async {
        guard phase != .ready, background.isEmpty else { return }
        phase = .starting
        do {
            try await engine.run { [relay] in $0.setListener(listener: relay) }
        } catch {
            phase = .failed(UserNotice(error, during: .openDatabase))
            return
        }
        await google.start(engine: engine)
        await sync.start(engine: engine)
        pushes?.start()
        guard background.isEmpty else { return }

        clock.onChange = { [weak self] zoneChanged in self?.dateSettingsChanged(zoneChanged) }
        clock.start()
        background = [
            Task { [weak self, relay] in
                for await changes in relay.changes {
                    await self?.reload(changes)
                }
            },
            Task { [weak self] in
                // The engine decides which calendars are due, so asking often is cheap.
                while !Task.isCancelled {
                    await self?.refreshDueCalendars()
                    try? await Task.sleep(for: .seconds(300), tolerance: .seconds(60))
                }
            },
        ]
        await reload(ChangeSet(calendars: true, events: true, alerts: false, settings: true))
        phase = .ready
        alerts.start()
        await iCloud.start(engine: engine)
        google.refresh(whenever: NetworkReturn.events())
        #if os(macOS)
            sync.sync(whenever: [AppActivation.events(), NetworkReturn.events()])
        #else
            sync.sync(whenever: [NetworkReturn.events()])
        #endif
    }

    /// Refreshes clock, iCloud permissions, sync state, push settings, and due calendars
    /// when returning to the foreground.
    func becameActive() async {
        guard phase == .ready else { return }
        clock.catchUp()
        await iCloud.recheck()
        async let synced: Void = sync.syncNow()
        // Notifications may have been turned on or off in Settings.
        async let updated: Void? = pushes?.update()
        await refreshDueCalendars()
        _ = await (synced, updated)
    }

    // MARK: Calling the engine

    /// Runs an engine command and sets `notice` on failure. Mutations arrive back via
    /// the engine listener; callers should not reload manually.
    @discardableResult
    func perform<T: Sendable>(
        _ activity: EngineActivity,
        _ work: @escaping @Sendable (EngineClient.Engine) throws -> T
    ) async -> T? {
        do {
            return try await engine.run(work)
        } catch {
            notice = UserNotice(error, during: activity)
            return nil
        }
    }

    private func reload(_ changes: ChangeSet) async {
        if changes.calendars {
            if let loaded = await perform(.loadEvents, { try $0.calendars() }) {
                calendars = loaded
            }
        }
        // A calendar's color and visibility show in its occurrences.
        if changes.events || changes.calendars {
            await reloadOccurrences()
        }
        if changes.events || changes.calendars { await google.reload() }
        if changes.alerts {
            alertsRevision += 1
            alerts.alertsMayHaveChanged()
        }
        if changes.settings {
            settingsRevision += 1
        }
    }

    private func reloadOccurrences() async {
        let days = visibleDays
        let today = clock.today
        let context = clock.context
        let instants = context.instants(in: days)
        let ofToday = days.contains(today) ? nil : context.instants(in: today..<today + 1)
        let loaded = await perform(.loadEvents) { engine in
            (
                try engine.occurrences(startMs: instants.lowerBound, endMs: instants.upperBound),
                try ofToday.map {
                    try engine.occurrences(startMs: $0.lowerBound, endMs: $0.upperBound)
                }
            )
        }
        // Ignore stale results if the visible range changed while loading.
        guard let loaded, days == visibleDays, today == clock.today else { return }
        occurrences = loaded.0
        todaysOccurrences =
            loaded.1 ?? loaded.0.filter { $0.days(in: context).contains(today) }
        if let id = selectedOccurrenceID, occurrence(id: id) == nil { selectedOccurrenceID = nil }
        if let id = openDetail?.occurrenceID, occurrence(id: id) == nil { openDetail = nil }
    }

    private func refreshDueCalendars() async {
        // A failed refresh shows in the calendar's or account's status, not as a notice.
        _ = try? await engine.runAsync { try await $0.refreshDueCalendars() }
        await google.reload()
    }

    private func dateSettingsChanged(_ zoneChanged: Bool) {
        updateVisibleDays()
        Task {
            if zoneChanged {
                let zone = clock.context.calendar.timeZone.identifier
                _ = try? await engine.run { try $0.setDeviceZone(zone: zone) }
            }
            // Only now, or alerts could be planned for the old zone.
            alerts.alertsMayHaveChanged()
            await reloadOccurrences()
        }
    }

    // MARK: Moving around

    var periodTitle: String {
        viewMode.title(for: focusedDay, today: clock.today, in: clock.context)
    }

    var shortPeriodTitle: String { viewMode.shortTitle(for: focusedDay, in: clock.context) }

    func setViewMode(_ mode: ViewMode) {
        guard mode != viewMode else { return }
        // Preserve the selected day when switching views, falling back to today if visible.
        if let selectedDay, visibleDays.contains(selectedDay) {
            focusedDay = selectedDay
        } else if visibleDays.contains(clock.today) {
            focusedDay = clock.today
        }
        closePopovers()
        viewMode = mode
        defaults.set(mode.rawValue, forKey: Self.viewModeKey)
        updateVisibleDays()
    }

    /// Moves the period so it contains `day`, and selects the day.
    func go(to day: Day) {
        closePopovers()
        selectedOccurrenceID = nil
        focusedDay = day
        selectedDay = day
        updateVisibleDays()
    }

    func goToToday() {
        go(to: clock.today)
        todayRequests += 1
    }

    /// Loads these days from now on, whatever `viewMode` is. The iPhone's views turn like
    /// pages, so they load the pages on both sides of the one on screen.
    func show(_ days: Range<Day>, around day: Day) {
        pagedDays = days
        focusedDay = day
        selectedDay = day
        updateVisibleDays()
    }

    /// Moves by whole periods: days, weeks, or months.
    func movePeriod(by offset: Int) {
        closePopovers()
        selectedOccurrenceID = nil
        selectedDay = nil
        focusedDay = viewMode.moving(focusedDay, by: offset)
        updateVisibleDays()
    }

    func closePopovers() {
        pendingClick?.cancel()
        openDetail = nil
        openCard = nil
        openDayList = nil
    }

    private func updateVisibleDays() {
        periodDays = viewMode.period(containing: focusedDay, in: clock.context)
        let days =
            pagedDays ?? viewMode.visibleDays(containing: focusedDay, in: clock.context)
        guard days != visibleDays else { return }
        visibleDays = days
        Task { await reloadOccurrences() }
    }

    private static let viewModeKey = "ViewMode"
    private static let largeEditorKey = "LargeEditor"
    private static let hiddenAgendaKey = "AgendaHidden"

    // MARK: Looking things up

    func occurrence(id: String) -> OccurrenceView? {
        occurrences.first { $0.id == id } ?? todaysOccurrences.first { $0.id == id }
    }

    /// The occurrence that is open in the editor, if it is loaded.
    var editedOccurrenceID: String? {
        guard let draft = editorRequest?.draft, let id = draft.eventId else { return nil }
        return occurrences.first { $0.eventId == id && $0.key == draft.key }?.id
    }

    func calendar(id: String) -> CalendarView? {
        calendars.first { $0.id == id }
    }

    var selectedOccurrence: OccurrenceView? {
        selectedOccurrenceID.flatMap(occurrence)
    }
}
