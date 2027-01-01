import DazeFFI
import Foundation
import SwiftUI

/// Root application state and engine command coordinator, shared via SwiftUI environment.
///
/// The engine is the source of truth. Commands mutate the engine and return; the engine emits
/// a `ChangeSet`, and `reload(_:)` is the single path that updates `calendars` and
/// `occurrences`.
@Observable
final class AppModel {
    enum Phase: Equatable {
        case starting
        case ready
        /// Opening the database failed; calling `start()` retries.
        case failed(UserNotice)
    }

    let engine: EngineClient
    let clock: SystemClock
    let alerts: AlertScheduler
    let iCloud: ICloudConnection
    let google: GoogleAccounts
    let sync: SyncModel
    /// Push-delivered alert handler on iOS; nil on macOS, which schedules local notifications via `alerts`.
    let pushes: PushedAlerts?
    let reminders: ReminderModel
    let appearance: AppearanceSettings
    #if os(macOS)
        let menuBar: MenuBarSettings
        /// Replaced at launch by `AppDelegate`; previews and tests keep this one, which has no updater.
        var updates = UpdateModel()
    #endif
    /// Main-window recurrence scope prompter. Sheets must own a separate `EditScopePrompter`.
    let scopePrompter = EditScopePrompter()

    private(set) var phase = Phase.starting

    // MARK: Engine state

    /// Every calendar, in sidebar order.
    private(set) var calendars: [CalendarView] = []
    /// Calendars that are being merged into others.
    private(set) var merges: [MergeView] = []
    /// Occurrences in `loadedDays`, sorted by start time.
    private(set) var occurrences: [OccurrenceView] = []
    /// Today's occurrences for the agenda panel, independent of `loadedDays`.
    private(set) var todaysOccurrences: [OccurrenceView] = []
    /// Incremented whenever alert rules, defaults, or pending alerts may have changed.
    private(set) var alertsRevision = 0
    /// Incremented whenever `appSettings` may have changed.
    private(set) var settingsRevision = 0
    /// Incremented after each occurrence reload to trigger calendar view animations.
    private(set) var reloads = 0

    // MARK: View state

    /// Anchor day for the current period.
    private(set) var focusedDay: Day
    private(set) var viewMode: ViewMode
    /// Days in the active period (excluding leading/trailing month padding).
    private(set) var periodDays: Range<Day>
    /// Days currently displayed (including adjacent swipe pages on iPhone).
    private(set) var visibleDays: Range<Day>
    /// Day range loaded in `occurrences`. On macOS, extends several weeks past `visibleDays`
    /// so scrolling, page turns, and view-mode switches have preloaded events.
    private(set) var loadedDays: Range<Day>

    /// Incremented each time the user navigates to today so the calendar scrolls to now
    /// even when today is already visible.
    private(set) var todayRequests = 0
    /// Most recent calendar navigation motion, driving page and zoom transitions.
    let travel = Travel()
    /// Temporary scale factor applied during an active trackpad pinch gesture before switching views.
    var pinch: CGFloat = 1

    /// Active day for keyboard navigation and new-event defaults.
    var selectedDay: Day?
    /// The selected event's `OccurrenceView.id`.
    /// Selecting an occurrence clears any selected reminder.
    var selectedOccurrenceID: String? { didSet { reminders.selectedID = nil } }
    /// Currently open detail popover and its anchor.
    var openDetail: DetailPresentation? {
        didSet { if openDetail != nil { reminders.openDetail = nil } }
    }
    /// Event currently presented in the iOS detail sheet.
    var openCard: OccurrenceView?
    /// The day whose "+N more" list is open.
    var openDayList: Day?
    /// The time grid's open "+N more" list.
    var openMore: OpenMore?
    /// Non-nil while the event editor is open.
    var editorRequest: EditorRequest? {
        didSet {
            // Constructed once per request so background reloads don't overwrite unsaved edits.
            editorForm = editorRequest.map {
                EventForm(
                    draft: $0.draft, existing: $0.existing, isRecurring: $0.isRecurring,
                    calendars: calendars, context: clock.context)
            }
        }
    }
    /// Presents the discard-changes confirmation dialog.
    var asksToDiscard = false
    /// Active editor form state, also used to render the live calendar preview.
    private(set) var editorForm: EventForm?
    /// Whether the macOS editor is expanded into the centered panel layout.
    var editorIsLarge: Bool {
        didSet { defaults.set(editorIsLarge, forKey: Self.largeEditorKey) }
    }
    /// Whether the macOS agenda sidebar is visible.
    var showsAgenda: Bool { didSet { defaults.set(!showsAgenda, forKey: Self.hiddenAgendaKey) } }
    var showsSearch = false
    /// Target settings page when opening settings; iOS consumes and resets this to `.general`.
    var settingsDestination = SettingsDestination.general
    /// Current error notice presented to the user.
    var notice: UserNotice?

    /// Opens a conference call URL; replaceable in tests.
    @ObservationIgnored var openCall: (ConferenceView) -> Void = { CallOpener.join($0) }
    @ObservationIgnored private let relay = EngineChangeRelay()
    @ObservationIgnored private let defaults: UserDefaults
    /// Delayed single-click task awaiting potential double-click cancellation.
    @ObservationIgnored var pendingClick: Task<Void, Never>?
    /// In-progress startup task shared by all callers awaiting an initialized engine.
    @ObservationIgnored private var starting: Task<Void, Never>?
    @ObservationIgnored private var background: [Task<Void, Never>] = []
    /// Explicit day range override used by paged iOS views; see `show(_:around:)`.
    @ObservationIgnored private var pagedDays: Range<Day>?

    init(
        engine: EngineClient, clock: SystemClock = SystemClock(), defaults: UserDefaults = .standard,
        alerts: AlertScheduler? = nil, iCloud: ICloudConnection? = nil,
        google: GoogleAccounts? = nil, sync: SyncModel? = nil, pushes: PushedAlerts? = nil,
        reminders: RemindersConnection? = nil
    ) {
        self.engine = engine
        self.clock = clock
        self.defaults = defaults
        self.alerts = alerts ?? AlertScheduler(engine: engine)
        self.iCloud = iCloud ?? ICloudConnection(bridge: nil)
        self.google = google ?? GoogleAccounts(clientID: nil)
        self.sync = sync ?? SyncModel()
        self.pushes = pushes
        self.reminders = ReminderModel(
            engine: engine, connection: reminders ?? RemindersConnection(bridge: nil),
            defaults: defaults)
        appearance = AppearanceSettings(defaults: defaults)
        #if os(macOS)
            menuBar = MenuBarSettings(defaults: defaults)
        #endif
        editorIsLarge = defaults.bool(forKey: Self.largeEditorKey)
        showsAgenda = !defaults.bool(forKey: Self.hiddenAgendaKey)
        let mode = defaults.string(forKey: Self.viewModeKey).flatMap(ViewMode.init) ?? .month
        viewMode = mode
        focusedDay = clock.today
        periodDays = mode.period(containing: clock.today, in: clock.context)
        let days = mode.visibleDays(containing: clock.today, in: clock.context)
        visibleDays = days
        loadedDays = MonthScroll.daysToLoad(around: days, loaded: days)
        self.sync.onAlertsDismissed = { [alerts = self.alerts] in
            alerts.withdraw($0)
            pushes?.withdraw($0)
        }
        pushes?.onFailure = { [weak self] in self?.notice = $0 }
        self.reminders.onFailure = { [weak self] in self?.notice = $0 }
        self.alerts.onJoin = { [weak self] in self?.openCall($0) }
        pushes?.onJoin = { [weak self] in self?.openCall($0) }
    }

    isolated deinit {
        background.forEach { $0.cancel() }
    }

    // MARK: Starting

    /// Opens the engine, loads initial data, and starts background tasks. Returns once the app is
    /// ready or has failed. Safe to call again after a failure; no-op once running.
    func start() async {
        // Await any in-progress startup before checking `phase`; iCloud connects after `phase == .ready`.
        if let starting { return await starting.value }
        guard phase != .ready else { return }
        let task = Task {
            await open()
            starting = nil
        }
        starting = task
        await task.value
    }

    private func open() async {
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

        clock.onChange = { [weak self] zoneChanged in self?.dateSettingsChanged(zoneChanged) }
        clock.start()
        background = [
            Task { [weak self, relay] in
                for await changes in relay.changes {
                    await self?.reload(changes)
                }
            },
            Task { [weak self] in
                // The engine tracks per-calendar refresh intervals, so polling frequently is cheap.
                while !Task.isCancelled {
                    await self?.refreshDueCalendars()
                    try? await Task.sleep(for: .seconds(300), tolerance: .seconds(60))
                }
            },
        ]
        await reload(
            ChangeSet(calendars: true, events: true, alerts: false, settings: true, reminders: true))
        phase = .ready
        alerts.start()
        await iCloud.start(engine: engine)
        await reminders.connection.start(engine: engine)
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
        // Retry opening the database if startup failed (e.g., background launch before first unlock).
        guard phase == .ready else { return await start() }
        clock.catchUp()
        await iCloud.recheck()
        await reminders.connection.recheck()
        async let synced: Void = sync.syncNow()
        // Notifications may have been turned on or off in Settings.
        async let updated: Void? = pushes?.update()
        await refreshDueCalendars()
        _ = await (synced, updated)
    }

    /// Refreshes all calendars and uploads updated alerts for `BackgroundRefresh`. Returns true
    /// only after alert updates reach the server, because iOS suspends the app shortly after
    /// completion. Never prompts for permissions or presents UI errors.
    ///
    /// On task cancellation, no further steps start; any in-flight engine step completes either
    /// immediately or on the next launch.
    func refreshInBackground() async -> Bool {
        await start()
        guard phase == .ready, !Task.isCancelled else { return false }
        clock.catchUp()
        let zone = clock.context.calendar.timeZone.identifier
        await iCloud.fetch()
        do {
            // All-day alerts depend on the device time zone, which may have changed while suspended.
            try await engine.run { try $0.setDeviceZone(zone: zone) }
            guard !Task.isCancelled else { return false }
            try await engine.runAsync { try await $0.refreshEverything() }
        } catch {
            // Retry on the next background refresh or foreground launch.
            return false
        }
        guard !Task.isCancelled else { return false }
        await pushes?.update()
        return true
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
            if let loaded = await perform(
                .loadEvents, { (try $0.calendars(), try $0.merges()) })
            {
                (calendars, merges) = loaded
            }
        }
        // Calendar color and visibility changes affect rendered occurrences.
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
        if changes.reminders {
            reminders.changed()
            reloadReminders()
        }
    }

    /// Reloads reminders asynchronously so EventKit latency does not block event updates.
    private func reloadReminders() {
        Task { await reminders.reload(loadedDays) }
    }

    private func reloadOccurrences() async {
        let days = loadedDays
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
        // Ignore stale results if the range changed while loading.
        guard let loaded, days == loadedDays, today == clock.today else { return }
        occurrences = loaded.0
        reloads += 1
        todaysOccurrences =
            loaded.1 ?? loaded.0.filter { $0.days(in: context).contains(today) }
        if let id = selectedOccurrenceID, occurrence(id: id) == nil { selectedOccurrenceID = nil }
        if let id = openDetail?.occurrenceID, occurrence(id: id) == nil { openDetail = nil }
    }

    private func refreshDueCalendars() async {
        // Refresh failures are surfaced in calendar/account status rather than as modal alerts.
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
            // Re-evaluate alerts after updating the device time zone.
            alerts.alertsMayHaveChanged()
            reloadReminders()
            await reloadOccurrences()
        }
    }

    // MARK: Navigation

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
        let (oldMode, oldDays) = (viewMode, visibleDays)
        viewMode = mode
        defaults.set(mode.rawValue, forKey: Self.viewModeKey)
        updateVisibleDays(turnsPage: false)
        if mode == .month || oldMode == .month {
            let monthDays = mode == .month ? visibleDays : oldDays
            travel.zoom(
                in: oldMode == .month,
                at: MonthScroll.center(
                    of: mode == .week || oldMode == .week ? nil : focusedDay,
                    inWeekOf: focusedDay, from: monthDays.lowerBound))
        }
    }

    /// Switches to a narrower or wider view mode anchored at `day` (used by pinch-to-zoom).
    func zoom(in isZoomingIn: Bool, at day: Day) {
        guard let mode = isZoomingIn ? viewMode.closer : viewMode.wider else { return }
        if isZoomingIn { selectedDay = day }
        setViewMode(mode)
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

    /// Overrides the loaded day range (used by iOS paged views to preload adjacent pages).
    func show(_ days: Range<Day>, around day: Day) {
        pagedDays = days
        focusedDay = day
        selectedDay = day
        updateVisibleDays()
    }

    /// Steps `focusedDay` by `offset` periods.
    func movePeriod(by offset: Int) {
        closePopovers()
        selectedOccurrenceID = nil
        selectedDay = nil
        focusedDay = viewMode.moving(focusedDay, by: offset)
        updateVisibleDays()
    }

    /// Updates visible and focused days as the macOS month view scrolls, clearing selection if the
    /// selected day scrolls off-screen.
    func scrollMonth(to top: Day) {
        guard viewMode == .month, pagedDays == nil, top != visibleDays.lowerBound else { return }
        closePopovers()
        visibleDays = MonthScroll.visibleDays(from: top)
        if let selectedDay, !visibleDays.contains(selectedDay) {
            self.selectedDay = nil
            selectedOccurrenceID = nil
        }
        focusedDay = MonthScroll.focus(at: top, today: clock.today)
        let period = viewMode.period(containing: focusedDay, in: clock.context)
        if period != periodDays { periodDays = period }
        loadVisibleDays()
    }

    func closePopovers() {
        pendingClick?.cancel()
        openDetail = nil
        openCard = nil
        openDayList = nil
        openMore = nil
        reminders.closeCards()
    }

    private func updateVisibleDays(turnsPage: Bool = true) {
        periodDays = viewMode.period(containing: focusedDay, in: clock.context)
        let days = pagedDays ?? viewMode.visibleDays(containing: focusedDay, in: clock.context)
        if turnsPage, viewMode != .month, days.lowerBound != visibleDays.lowerBound {
            travel.turnPage(by: days.lowerBound > visibleDays.lowerBound ? 1 : -1)
        }
        visibleDays = days
        loadVisibleDays()
    }

    private func loadVisibleDays() {
        let days = pagedDays ?? MonthScroll.daysToLoad(around: visibleDays, loaded: loadedDays)
        guard days != loadedDays else { return }
        loadedDays = days
        Task { await reloadOccurrences() }
        reloadReminders()
    }

    private static let viewModeKey = "ViewMode"
    private static let largeEditorKey = "LargeEditor"
    private static let hiddenAgendaKey = "AgendaHidden"

    // MARK: Showing changes

    /// True while the editor is displaying a live preview on the calendar. Suppresses occurrence
    /// reload animations so the saved event replaces its preview in place.
    var isShowingEdit: Bool { editorForm != nil }

    /// Waits briefly for the post-save reload so the saved event is rendered before its preview
    /// is dismissed. Times out quickly because edits outside `loadedDays` or no-op saves may not
    /// trigger a reload.
    func reloaded(since count: Int) async {
        for _ in 0..<30 where reloads == count {
            try? await Task.sleep(for: .milliseconds(10))
        }
    }

    // MARK: Lookups

    func occurrence(id: String) -> OccurrenceView? {
        occurrences.first { $0.id == id } ?? todaysOccurrences.first { $0.id == id }
    }

    /// Loaded occurrence ID corresponding to the active editor draft, if any.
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
