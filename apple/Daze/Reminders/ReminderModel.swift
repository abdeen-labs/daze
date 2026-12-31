import DazeFFI
import Foundation
import SwiftUI

/// Observable reminder state and mutations backed by the Rust engine.
///
/// The engine is the source of truth: mutations invoke engine commands and `AppModel`
/// calls `reload(_:)` when the engine notifies of changes.
@Observable
final class ReminderModel {
    /// Anchor identifying where a reminder detail card is presented.
    struct Detail: Equatable {
        var entryID: ReminderEntry.ID
        var anchor: DetailPresentation.Anchor
    }

    /// Pending completion toggle that has not yet persisted.
    private struct Tick {
        let isCompleted: Bool
        /// Nil once saving begins; the optimistic entry remains until reload confirms the state.
        var delay: Task<Void, Never>?
    }

    /// Unique occurrence of a reminder; repeating reminders keep the same ID across occurrences.
    private struct Instance: Hashable {
        let id: String
        let key: String

        init(_ reminder: ReminderView) {
            id = reminder.id
            key = reminder.key
        }
    }

    let connection: RemindersConnection

    /// Reminders due within the currently loaded date range.
    private(set) var due: [ReminderView] = []
    /// Overdue, today's, and undated reminders, independent of the visible date range.
    private(set) var overview = ReminderOverview(overdue: [], today: [], undated: [])
    private(set) var lists: [ReminderListView] = []
    /// Incremented whenever reminders, their lists, or their settings may have changed.
    private(set) var revision = 0
    /// Incremented whenever the loaded reminders changed. Views animate reminders when it changes.
    private(set) var reloads = 0

    /// Incremented each time the user checks a reminder off.
    private(set) var completions = 0

    /// Currently keyboard-selected reminder entry.
    var selectedID: ReminderEntry.ID?
    var openDetail: Detail?
    /// Reminder currently displayed in the iOS bottom sheet.
    var openCard: ReminderView?
    /// Non-nil while the reminder editor is open.
    var form: ReminderForm?
    var asksToDiscard = false
    /// Reminder awaiting delete confirmation.
    var toDelete: ReminderView?
    /// Whether undated reminders are expanded in the agenda.
    var showsUndated: Bool { didSet { defaults.set(showsUndated, forKey: Self.undatedKey) } }

    @ObservationIgnored var onFailure: (UserNotice) -> Void = { _ in }
    /// Delay before committing a completion toggle, giving the user time to undo.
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

    /// Loads reminders due in `days`, along with the overview and list metadata.
    func reload(_ days: Range<Day>) async {
        loads += 1
        let load = loads
        let (first, end) = (days.lowerBound.localDate, days.upperBound.localDate)
        do {
            let loaded = try await engine.runReminders { try Self.load(first, end, from: $0) }
            // Discard stale results if a newer reload started.
            guard load == loads else { return }
            hasFailed = false
            let before = Set(everything.map(\.id))
            if due != loaded.due || overview != loaded.overview { reloads += 1 }
            if due != loaded.due { due = loaded.due }
            if overview != loaded.overview { overview = loaded.overview }
            if lists != loaded.lists { lists = loaded.lists }
            settleTicks()
            keepSelection(before)
        } catch {
            guard load == loads, !hasFailed else { return }
            // Surface load errors once until a reload succeeds.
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

    /// Clears optimistic completion entries once reloaded data matches the saved state.
    private func settleTicks() {
        guard !ticks.isEmpty else { return }
        let shown = Dictionary(
            everything.map { (Instance($0), $0.isCompleted) }, uniquingKeysWith: { a, _ in a })
        for (instance, tick) in ticks where tick.delay == nil {
            if shown[instance] != !tick.isCompleted { ticks[instance] = nil }
        }
    }

    /// Clears selection and open details for reminders that are no longer loaded. `before` holds previously loaded IDs.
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
        // Preserve a card opened from search if it was never part of the loaded set.
        if let card = openCard, before.contains(card.id) {
            openCard = all.first { $0.id == card.id && ($0.key == card.key || !card.repeats) }
        }
    }

    /// Returns true if this exact `ReminderView` snapshot is currently loaded.
    func isLoaded(_ reminder: ReminderView) -> Bool { everything.contains(reminder) }

    // MARK: Reading

    /// Returns calendar entries for `days` using the currently loaded reminders.
    func entries(in days: Range<Day>, today: Day) -> [ReminderEntry] {
        ReminderEntry.entries(due: due, overdue: overview.overdue, in: days, today: today)
    }

    /// Incomplete overdue and today reminders, oldest first, for the menu bar and agenda.
    /// Recently checked reminders remain visible until their completion delay commits.
    var today: [ReminderView] { overview.overdue + overview.today.filter { !$0.isCompleted } }

    /// Looks up a reminder entry by ID across loaded days, today, undated, and overdue sets.
    func entry(id: ReminderEntry.ID, today: Day) -> ReminderEntry? {
        let all = due + overview.today + overview.undated
        return all.map { ReminderEntry($0, on: $0.due?.day ?? today) }.first { $0.id == id }
            ?? overview.overdue.map { ReminderEntry($0, on: today, isCarried: true) }
            .first { $0.id == id }
    }

    func list(id: String) -> ReminderListView? { lists.first { $0.id == id } }

    /// Returns the effective completion state, including unpersisted optimistic toggles.
    func isCompleted(_ reminder: ReminderView) -> Bool {
        ticks[Instance(reminder)]?.isCompleted ?? reminder.isCompleted
    }

    func isOverdue(_ reminder: ReminderView, nowMs: Int64) -> Bool {
        reminder.isOverdue(nowMs: nowMs) && !isCompleted(reminder)
    }

    // MARK: Checking off

    /// Toggles completion state. Completions wait for `patience` before committing so an
    /// accidental click can be undone before a repeating reminder advances to its next occurrence.
    func toggle(_ reminder: ReminderView) {
        guard reminder.canEdit else { return }
        let instance = Instance(reminder)
        if let tick = ticks[instance] {
            // Ignore taps while a save is already in flight.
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
        completions += 1
        ticks[instance] = Tick(
            isCompleted: true,
            delay: Task { [patience] in
                try? await Task.sleep(for: patience)
                guard !Task.isCancelled else { return }
                await save(instance)
            })
    }

    /// Immediately commits all pending completion toggles (e.g., before app termination).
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
        // Normally cleared by the subsequent reload; fall back to a timeout if no reload arrives.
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
        let invalid = Theme.Motion.run { form.checkForSaving() }
        guard invalid == nil else { return }
        let (draft, original) = (form.draft, form.isNew ? nil : form.original)
        form.beginSaving()
        do {
            _ = try await engine.runReminders { try $0.saveReminder(draft: draft, original: original) }
            if self.form === form { self.form = nil }
        } catch {
            Theme.Motion.run { form.saveFailed(error) }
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
