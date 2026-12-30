import DazeFFI
import Foundation

/// The system's reminders as the calendar shows them, and the commands that change them.
///
/// The engine is the source of truth, as for events: a command calls it, and `AppModel` calls
/// `reload(_:)` once the engine reports the change.
@Observable
final class ReminderModel {
    /// Where the open card is anchored.
    struct Detail: Equatable {
        var entryID: ReminderEntry.ID
        var anchor: DetailPresentation.Anchor
    }

    /// A checkbox that was clicked and isn't saved yet.
    private struct Tick {
        let isCompleted: Bool
        /// Nil once saving started. The tick then stays until the reload shows the result.
        var delay: Task<Void, Never>?
    }

    /// One instance of a reminder. A repeating one keeps its ID when it moves on.
    private struct Instance: Hashable {
        let id: String
        let key: String

        init(_ reminder: ReminderView) {
            id = reminder.id
            key = reminder.key
        }
    }

    let connection: RemindersConnection

    /// Due in the days on screen.
    private(set) var due: [ReminderView] = []
    /// Overdue, due today, and undated, whatever is on screen.
    private(set) var overview = ReminderOverview(overdue: [], today: [], undated: [])
    private(set) var lists: [ReminderListView] = []
    /// Incremented whenever reminders, their lists, or their settings may have changed.
    private(set) var revision = 0

    /// The entry the keyboard acts on.
    var selectedID: ReminderEntry.ID?
    var openDetail: Detail?
    /// The reminder in the card on iPhone.
    var openCard: ReminderView?
    /// Non-nil while the reminder editor is open.
    var form: ReminderForm?
    var asksToDiscard = false
    /// The reminder the user is asked about before it is deleted.
    var toDelete: ReminderView?
    /// Whether the agenda lists reminders without a due date.
    var showsUndated: Bool { didSet { defaults.set(showsUndated, forKey: Self.undatedKey) } }

    @ObservationIgnored var onFailure: (UserNotice) -> Void = { _ in }
    /// How long a click on a checkbox can be taken back before it is saved.
    @ObservationIgnored private let patience: Duration
    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private let engine: EngineClient
    @ObservationIgnored private var loads = 0
    @ObservationIgnored private var hasFailed = false
    private var ticks: [Instance: Tick] = [:]

    init(
        engine: EngineClient, connection: RemindersConnection, defaults: UserDefaults = .standard,
        patience: Duration = .seconds(3)
    ) {
        self.engine = engine
        self.connection = connection
        self.defaults = defaults
        self.patience = patience
        showsUndated = defaults.bool(forKey: Self.undatedKey)
    }

    var isConnected: Bool { connection.state == .connected }

    // MARK: Loading

    private struct Loaded: Sendable {
        var due: [ReminderView]
        var overview: ReminderOverview
        var lists: [ReminderListView]
    }

    /// Reads what shows in `days`.
    func reload(_ days: Range<Day>) async {
        loads += 1
        let load = loads
        let (first, end) = (days.lowerBound.localDate, days.upperBound.localDate)
        do {
            let loaded = try await engine.runReminders { try Self.load(first, end, from: $0) }
            // A later call has newer data, or other days.
            guard load == loads else { return }
            hasFailed = false
            let before = Set(everything.map(\.id))
            if due != loaded.due { due = loaded.due }
            if overview != loaded.overview { overview = loaded.overview }
            if lists != loaded.lists { lists = loaded.lists }
            settleTicks()
            keepSelection(before)
        } catch {
            guard load == loads, !hasFailed else { return }
            // Said once, not on every change in the system.
            hasFailed = true
            onFailure(UserNotice(error, during: .loadReminders))
        }
    }

    func changed() { revision += 1 }

    func closeCards() {
        openDetail = nil
        openCard = nil
    }

    nonisolated private static func load(
        _ first: LocalDate, _ end: LocalDate, from engine: EngineClient.Engine
    ) throws -> Loaded {
        Loaded(
            due: try engine.reminders(first: first, end: end),
            overview: try engine.reminderOverview(), lists: try engine.reminderSettings().lists)
    }

    private var everything: [ReminderView] {
        due + overview.overdue + overview.today + overview.undated
    }

    /// Drops the ticks whose result has arrived.
    private func settleTicks() {
        guard !ticks.isEmpty else { return }
        let shown = Dictionary(
            everything.map { (Instance($0), $0.isCompleted) }, uniquingKeysWith: { a, _ in a })
        for (instance, tick) in ticks where tick.delay == nil {
            if shown[instance] != !tick.isCompleted { ticks[instance] = nil }
        }
    }

    /// Lets go of what is gone. `before` are the reminders that were loaded until now.
    private func keepSelection(_ before: Set<String>) {
        let all = everything
        let shown = Set(
            all.flatMap { reminder in
                [true, false].map {
                    ReminderEntry(reminder, on: Day(number: 0), isCarried: $0).id
                }
            })
        if let selectedID, !shown.contains(selectedID) { self.selectedID = nil }
        if let openDetail, !shown.contains(openDetail.entryID) { self.openDetail = nil }
        // One opened from the search needn't be loaded.
        if let card = openCard, before.contains(card.id) {
            openCard = all.first { $0.id == card.id && ($0.key == card.key || !card.repeats) }
        }
    }

    /// Whether this exact state of a reminder is what the calendar shows.
    func isLoaded(_ reminder: ReminderView) -> Bool { everything.contains(reminder) }

    // MARK: Reading

    /// What shows in `days`, which must be loaded.
    func entries(in days: Range<Day>, today: Day) -> [ReminderEntry] {
        ReminderEntry.entries(due: due, overdue: overview.overdue, in: days, today: today)
    }

    /// Open reminders that are overdue or due today, the oldest first. For the menu bar and
    /// the agenda. A reminder that was just checked stays until it is saved.
    var today: [ReminderView] { overview.overdue + overview.today.filter { !$0.isCompleted } }

    /// An entry on screen or in the agenda, which shows today and what has no date.
    func entry(id: ReminderEntry.ID, today: Day) -> ReminderEntry? {
        let all = due + overview.today + overview.undated
        return all.map { ReminderEntry($0, on: $0.due?.day ?? today) }.first { $0.id == id }
            ?? overview.overdue.map { ReminderEntry($0, on: today, isCarried: true) }
            .first { $0.id == id }
    }

    func list(id: String) -> ReminderListView? { lists.first { $0.id == id } }

    /// Whether the checkbox shows a check, which it does as soon as it is clicked.
    func isCompleted(_ reminder: ReminderView) -> Bool {
        ticks[Instance(reminder)]?.isCompleted ?? reminder.isCompleted
    }

    func isOverdue(_ reminder: ReminderView, nowMs: Int64) -> Bool {
        reminder.isOverdue(nowMs: nowMs) && !isCompleted(reminder)
    }

    // MARK: Checking off

    /// Checks a reminder off, or takes that back. A check is saved after a moment, so a slip
    /// costs nothing: once saved, a repeating reminder has moved to its next date.
    func toggle(_ reminder: ReminderView) {
        guard reminder.canEdit else { return }
        let instance = Instance(reminder)
        if let tick = ticks[instance] {
            // While it is being saved, there is nothing to take back yet.
            guard let delay = tick.delay else { return }
            delay.cancel()
            ticks[instance] = nil
            return
        }
        let isCompleted = !reminder.isCompleted
        guard isCompleted else {
            ticks[instance] = Tick(isCompleted: false)
            Task { await save(instance) }
            return
        }
        ticks[instance] = Tick(
            isCompleted: true,
            delay: Task { [patience] in
                try? await Task.sleep(for: patience)
                guard !Task.isCancelled else { return }
                await save(instance)
            })
    }

    /// Saves what was checked a moment ago. Call before the app may stop running.
    func flush() async {
        for (instance, tick) in ticks where tick.delay != nil {
            tick.delay?.cancel()
            await save(instance)
        }
    }

    var hasUnsavedTicks: Bool { ticks.values.contains { $0.delay != nil } }

    private func save(_ instance: Instance) async {
        guard let isCompleted = ticks[instance]?.isCompleted else { return }
        ticks[instance] = Tick(isCompleted: isCompleted)
        let saved = await perform(.completeReminder) {
            try $0.setReminderCompleted(
                id: instance.id, key: instance.key, isCompleted: isCompleted)
        } != nil
        guard saved else {
            ticks[instance] = nil
            return
        }
        // The reload that follows takes the tick away. In case it never comes:
        Task {
            try? await Task.sleep(for: .seconds(2))
            if let tick = ticks[instance], tick.delay == nil { ticks[instance] = nil }
        }
    }

    // MARK: Changing

    @discardableResult
    func reschedule(_ reminder: ReminderView, to due: ReminderDueView) async -> Bool {
        await perform(.saveReminder) {
            try $0.rescheduleReminder(id: reminder.id, key: reminder.key, due: due)
        } != nil
    }

    func delete(_ reminder: ReminderView) async {
        await perform(.deleteReminder) { try $0.deleteReminder(id: reminder.id) }
    }

    func detail(of reminder: ReminderView) async throws -> ReminderDetail {
        try await engine.runReminders { try $0.reminderDetail(id: reminder.id) }
    }

    /// Opens the editor for a new reminder.
    func create(due: ReminderDueView?, at clock: SystemClock) async {
        let draft = await perform(.createReminder) { try $0.draftForNewReminder(due: due) }
        if let draft { form = ReminderForm(draft: draft, lists: lists, context: clock.context, today: clock.today) }
    }

    func edit(_ reminder: ReminderView, at clock: SystemClock) async {
        let draft = await perform(.openReminder) { try $0.draftForReminder(id: reminder.id) }
        if let draft { form = ReminderForm(draft: draft, lists: lists, context: clock.context, today: clock.today) }
    }

    /// Closes the editor, prompting to discard if there are unsaved changes.
    func cancelEditing() {
        guard let form, !form.isSaving else { return }
        if form.isChanged { asksToDiscard = true } else { self.form = nil }
    }

    /// Saves the open form and closes it.
    func save() async {
        guard let form, !form.isSaving else { return }
        if !form.isNew, !form.isChanged {
            self.form = nil
            return
        }
        guard form.checkForSaving() == nil else { return }
        let (draft, original) = (form.draft, form.isNew ? nil : form.original)
        form.beginSaving()
        do {
            _ = try await engine.runReminders { try $0.saveReminder(draft: draft, original: original) }
            if self.form === form { self.form = nil }
        } catch {
            form.saveFailed(error)
        }
    }

    @discardableResult
    private func perform<T: Sendable>(
        _ activity: EngineActivity,
        _ work: @escaping @Sendable (EngineClient.Engine) throws -> T
    ) async -> T? {
        do {
            return try await engine.runReminders(work)
        } catch {
            onFailure(UserNotice(error, during: activity))
            return nil
        }
    }

    private static let undatedKey = "AgendaShowsUndatedReminders"
}
