import DazeFFI
import EventKit
import Synchronization

/// Bridges EventKit reminders to the Rust engine. Methods are invoked on engine threads.
nonisolated final class SystemReminderBridge: SystemReminderStore {
    let store: any ReminderStore
    private let patience: Duration
    private let turn = NSLock()

    /// `patience` sets the timeout for asynchronous EventKit fetches before failing.
    init(store: any ReminderStore, patience: Duration = .seconds(20)) {
        self.store = store
        self.patience = patience
    }

    func access() -> SystemAccess { store.access }

    /// Reconnects the store after access is granted at runtime. See `ReminderStore.reconnect()`.
    func reconnect() { turn.withLock { store.reconnect() } }

    func lists() throws -> [SystemReminderList] {
        try call { store.lists.map { SystemReminderList($0) } }
    }

    func defaultList() throws -> String? {
        try call { store.defaultList?.id }
    }

    func openReminders() throws -> [SystemReminder] {
        try call { try fetch(.open) }
    }

    func completedReminders(sinceMs: Int64) throws -> [SystemReminder] {
        try call { try fetch(.completed(since: Date(ms: sinceMs))) }
    }

    func findReminder(id: String) throws -> SystemReminder? {
        try call { store.reminder(withID: id).flatMap { SystemReminder($0) } }
    }

    func saveReminder(edit: SystemReminderEdit) throws -> SystemReminder {
        try call {
            let reminder = try edit.id.map(find) ?? store.makeReminder()
            return try transaction {
                for change in edit.changes { try apply(change, to: reminder) }
                try store.save(reminder)
                try store.commit()
                guard let saved = SystemReminder(reminder) else {
                    throw SystemCalendarError.NotFound
                }
                return saved
            }
        }
    }

    func removeReminder(id: String) throws {
        try call {
            let reminder = try find(id)
            try transaction {
                try store.remove(reminder)
                try store.commit()
            }
        }
    }

    // MARK: Finding

    private final class Answer: Sendable {
        let value = Mutex<FetchedReminders?>(nil)
    }

    /// Synchronously waits for an asynchronous EventKit fetch callback.
    private func fetch(_ query: ReminderQuery) throws -> [SystemReminder] {
        let answer = Answer()
        let arrived = DispatchSemaphore(value: 0)
        store.fetch(query) { fetched in
            answer.value.withLock { $0 = fetched }
            arrived.signal()
        }
        let deadline = DispatchTime.now() + .milliseconds(Int(patience / .milliseconds(1)))
        guard arrived.wait(timeout: deadline) == .success else {
            throw SystemCalendarError.Failed(message: "fetching reminders took too long")
        }
        guard let fetched = answer.value.withLock({ $0 }) else {
            throw SystemCalendarError.Failed(message: "fetching reminders failed")
        }
        return fetched.reminders.compactMap { SystemReminder($0) }
    }

    private func find(_ id: String) throws -> any StoreReminder {
        guard let reminder = store.reminder(withID: id) else { throw SystemCalendarError.NotFound }
        return reminder
    }

    // MARK: Changing

    private func apply(_ change: SystemReminderChange, to reminder: any StoreReminder) throws {
        switch change {
        case .list(let id):
            guard let list = store.lists.first(where: { $0.id == id }) else {
                throw SystemCalendarError.NotFound
            }
            reminder.home = list
        case .title(let text): reminder.name = text
        case .notes(let text): reminder.text = text
        case .url(let text):
            reminder.link = try text.map { text in
                guard let url = URL(string: text) else {
                    throw SystemCalendarError.Refused(message: "not a URL")
                }
                return url
            }
        case .due(let due):
            let components = try due.map { try DateComponents($0) }
            reminder.dueDateComponents = components
            // Set `timeZone` explicitly; otherwise EventKit stores due times as floating.
            reminder.zone = components?.timeZone
        case .priority(let value): reminder.priority = Int(value)
        case .completed(let isCompleted): reminder.isCompleted = isCompleted
        case .rule(let rule): reminder.rules = rule.map { [EKRecurrenceRule($0)] } ?? []
        case .addAlarm(let ms): reminder.addAlarm(EKAlarm(absoluteDate: Date(ms: ms)))
        case .removeAlarm(let ms):
            if let alarm = reminder.alarms?.first(where: { $0.plainDate?.ms == ms }) {
                reminder.removeAlarm(alarm)
            }
        }
    }

    private func transaction<T>(_ work: () throws -> T) throws -> T {
        do {
            return try work()
        } catch {
            store.discard()
            throw error
        }
    }

    /// Serializes EventKit calls and requires access to reminders.
    private func call<T>(_ work: () throws -> T) throws -> T {
        guard store.access == .full else { throw SystemCalendarError.NoAccess }
        return try turn.withLock {
            do {
                return try work()
            } catch let error as SystemCalendarError {
                throw error
            } catch {
                throw SystemCalendarError(error)
            }
        }
    }
}
