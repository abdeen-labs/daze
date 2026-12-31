import DazeFFI
import EventKit
import Synchronization

/// Live `ReminderStore` backed by `EKEventStore`. Creating it and checking access never prompt
/// the user.
///
/// `EKEventStore` is thread-safe, but its returned objects are not; `SystemReminderBridge`
/// serializes access.
nonisolated final class EventKitReminderStore: ReminderStore, @unchecked Sendable {
    private let current = Mutex(EKEventStore())
    private var store: EKEventStore { current.withLock { $0 } }
    private let record = AccessRecord {
        SystemAccess(EKEventStore.authorizationStatus(for: .reminder))
    }

    var access: SystemAccess { record.access }

    func requestAccess() async {
        // Refusal is reflected in `access`, not treated as a thrown error.
        if (try? await store.requestFullAccessToReminders()) == true { record.allow() }
    }

    func reconnect() { current.withLock { $0 = EKEventStore() } }

    var changes: AsyncStream<Void> {
        AsyncStream(bufferingPolicy: .bufferingNewest(1)) { continuation in
            let center = NotificationCenter.default
            nonisolated(unsafe) let token = center.addObserver(
                forName: .EKEventStoreChanged, object: nil, queue: nil
            ) { [weak self] change in
                // Observes every store because `reconnect()` replaces this one.
                guard let self, change.object as? EKEventStore === store else { return }
                continuation.yield()
            }
            continuation.onTermination = { _ in center.removeObserver(token) }
        }
    }

    var lists: [any StoreReminderList] { store.calendars(for: .reminder) }
    var defaultList: (any StoreReminderList)? { store.defaultCalendarForNewReminders() }

    func fetch(
        _ query: ReminderQuery, then receive: @escaping @Sendable (FetchedReminders?) -> Void
    ) {
        let predicate =
            switch query {
            case .open:
                store.predicateForIncompleteReminders(
                    withDueDateStarting: nil, ending: nil, calendars: nil)
            case .completed(let since):
                store.predicateForCompletedReminders(
                    withCompletionDateStarting: since, ending: nil, calendars: nil)
            }
        store.fetchReminders(matching: predicate) { reminders in
            receive(reminders.map(FetchedReminders.init))
        }
    }

    func reminder(withID id: String) -> (any StoreReminder)? {
        store.calendarItem(withIdentifier: id) as? EKReminder
    }

    func makeReminder() -> any StoreReminder { EKReminder(eventStore: store) }

    func save(_ reminder: any StoreReminder) throws {
        do {
            try store.save(cast(reminder), commit: false)
        } catch let error as NSError where error.domain == "Foundation._GenericObjCError" {
            // EventKit returns false without an error when there is nothing to save.
        }
    }

    func remove(_ reminder: any StoreReminder) throws {
        try store.remove(cast(reminder), commit: false)
    }

    func commit() throws { try store.commit() }
    func discard() { store.reset() }

    private func cast(_ reminder: any StoreReminder) throws -> EKReminder {
        guard let reminder = reminder as? EKReminder else { throw SystemCalendarError.NotFound }
        return reminder
    }
}

nonisolated extension EKCalendar: StoreReminderList {
    var accountID: String { source?.sourceIdentifier ?? "" }
    var accountName: String { source?.title ?? "" }
}

nonisolated extension EKReminder: StoreReminder {
    var localID: String { calendarItemIdentifier }

    var home: (any StoreReminderList)? {
        get { calendar }
        set { calendar = newValue as? EKCalendar }
    }
    var name: String {
        get { title ?? "" }
        set { title = newValue }
    }
    var text: String? {
        get { notes }
        set { notes = newValue }
    }
    var link: URL? {
        get { url }
        set { url = newValue }
    }
    var zone: TimeZone? {
        get { timeZone }
        set { timeZone = newValue }
    }
    var rules: [EKRecurrenceRule] {
        get { recurrenceRules ?? [] }
        set { recurrenceRules = newValue.isEmpty ? nil : newValue }
    }
}
