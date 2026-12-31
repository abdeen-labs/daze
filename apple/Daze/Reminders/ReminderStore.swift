import DazeFFI
import EventKit

/// Query filter for fetching reminders from the store.
nonisolated enum ReminderQuery: Equatable, Sendable {
    /// Incomplete reminders, dated or undated.
    case open
    case completed(since: Date)
}

/// Abstraction over `EKEventStore` reminder operations, enabling mock stores in tests.
nonisolated protocol ReminderStore: Sendable {
    var access: SystemAccess { get }
    /// Prompts the user for access to reminders if not yet determined.
    func requestAccess() async
    /// Reopens the store after access is granted; a store opened before authorization may continue
    /// returning empty results.
    func reconnect()
    /// Yields when reminders or authorization may have changed.
    var changes: AsyncStream<Void> { get }

    /// All reminder lists across all accounts.
    var lists: [any StoreReminderList] { get }
    var defaultList: (any StoreReminderList)? { get }
    /// Fetches matching reminders across all lists. Completion runs on an arbitrary thread; passes nil on failure.
    func fetch(_ query: ReminderQuery, then receive: @escaping @Sendable (FetchedReminders?) -> Void)
    func reminder(withID id: String) -> (any StoreReminder)?
    func makeReminder() -> any StoreReminder

    // Changes are staged until `commit()`; `discard()` drops staged edits and resets cached objects.
    func save(_ reminder: any StoreReminder) throws
    func remove(_ reminder: any StoreReminder) throws
    func commit() throws
    func discard()
}

/// Wraps EventKit reminders delivered on an arbitrary callback thread.
/// `EKReminder` instances are not thread-safe; ownership transfers exclusively to the receiver.
nonisolated struct FetchedReminders: @unchecked Sendable {
    let reminders: [any StoreReminder]
}

nonisolated protocol StoreReminderList: AnyObject {
    var id: String { get }
    var name: String { get }
    /// `#RRGGBB`.
    var hex: String { get }
    var allowsChanges: Bool { get }
    var accountID: String { get }
    var accountName: String { get }
}

/// Reminder fields exposed in EventKit's model.
nonisolated protocol StoreReminder: AnyObject {
    var localID: String { get }
    var completionDate: Date? { get }

    var home: (any StoreReminderList)? { get set }
    var name: String { get set }
    var text: String? { get set }
    var link: URL? { get set }
    var dueDateComponents: DateComponents? { get set }
    var zone: TimeZone? { get set }
    /// EventKit priority: 0 (none) or 1 (highest) through 9 (lowest).
    var priority: Int { get set }
    var isCompleted: Bool { get set }
    var rules: [EKRecurrenceRule] { get set }
    var alarms: [EKAlarm]? { get }
    func addAlarm(_ alarm: EKAlarm)
    func removeAlarm(_ alarm: EKAlarm)
}
