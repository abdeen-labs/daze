import DazeFFI
import EventKit

/// Which reminders to fetch.
nonisolated enum ReminderQuery: Equatable, Sendable {
    /// Not completed, with or without a due date.
    case open
    case completed(since: Date)
}

/// Abstraction over the reminders of `EKEventStore` so tests can substitute a fake store.
nonisolated protocol ReminderStore: Sendable {
    var access: SystemAccess { get }
    /// Prompts the user for access to reminders if not yet determined.
    func requestAccess() async
    /// Yields when reminders or authorization may have changed.
    var changes: AsyncStream<Void> { get }

    /// The lists of every account.
    var lists: [any StoreReminderList] { get }
    var defaultList: (any StoreReminderList)? { get }
    /// Searches every list. Calls back on any thread, with nil if the search failed.
    func fetch(_ query: ReminderQuery, then receive: @escaping @Sendable (FetchedReminders?) -> Void)
    func reminder(withID id: String) -> (any StoreReminder)?
    func makeReminder() -> any StoreReminder

    // Changes are staged until `commit()`; `discard()` drops staged edits and resets cached objects.
    func save(_ reminder: any StoreReminder) throws
    func remove(_ reminder: any StoreReminder) throws
    func commit() throws
    func discard()
}

/// EventKit hands over its objects on another thread. They aren't thread-safe, so the receiver
/// must be the only one to use them from then on.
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
    /// 0 for none, then 1 (highest) to 9.
    var priority: Int { get set }
    var isCompleted: Bool { get set }
    var rules: [EKRecurrenceRule] { get set }
    var alarms: [EKAlarm]? { get }
    func addAlarm(_ alarm: EKAlarm)
    func removeAlarm(_ alarm: EKAlarm)
}
