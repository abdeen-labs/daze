import DazeFFI
import EventKit
import Foundation

@testable import Daze

/// In-memory EventKit reminder store fake. Changes take effect only after `save` and `commit`,
/// and `discard()` rolls them back.
nonisolated final class FakeReminderStore: ReminderStore, @unchecked Sendable {
    var access: SystemAccess
    /// Access level returned when permission is requested.
    var answer = SystemAccess.full
    private(set) var requests = 0
    /// Like EventKit, returns nothing after access is granted until it is reconnected.
    private var isStale = false
    var listList: [FakeReminderList]
    var defaultListID: String?
    private(set) var items: [FakeReminder] = []
    /// Thrown when a reminder is saved.
    var failure: (any Error)?
    /// Controls how `fetch` completes (succeeds, returns `nil`, or never invokes the callback).
    var fetching = Fetching.works
    enum Fetching { case works, fails, hangs }

    let changes: AsyncStream<Void>
    private let notice: AsyncStream<Void>.Continuation
    private var staged: [FakeReminder] = []
    private var removed: [FakeReminder] = []

    init(access: SystemAccess = .full, lists: [FakeReminderList]) {
        self.access = access
        listList = lists
        defaultListID = lists.first?.id
        (changes, notice) = AsyncStream.makeStream(bufferingPolicy: .bufferingNewest(1))
    }

    /// Inserts a reminder simulating an external change.
    func add(_ reminder: FakeReminder) {
        reminder.saved = reminder.fields
        items.append(reminder)
        notice.yield()
    }

    func requestAccess() async {
        requests += 1
        access = answer
        isStale = true
        notice.yield()
    }

    func reconnect() { isStale = access != .full }

    var lists: [any StoreReminderList] { isStale ? [] : listList }
    var defaultList: (any StoreReminderList)? { listList.first { $0.id == defaultListID } }

    func fetch(_ query: ReminderQuery, then receive: @escaping @Sendable (FetchedReminders?) -> Void) {
        let found = items.filter { item in
            switch query {
            case .open: !item.saved.isCompleted
            case .completed(let since): item.saved.completionDate.map { $0 >= since } ?? false
            }
        }
        let answer = FetchedReminders(reminders: found)
        switch fetching {
        case .works: DispatchQueue.global().async { receive(answer) }
        case .fails: DispatchQueue.global().async { receive(nil) }
        case .hangs: break
        }
    }

    func reminder(withID id: String) -> (any StoreReminder)? { items.first { $0.localID == id } }
    func makeReminder() -> any StoreReminder { FakeReminder("new-\(items.count)") }

    func save(_ reminder: any StoreReminder) throws {
        if let failure { throw failure }
        staged.append(reminder as! FakeReminder)
    }

    func remove(_ reminder: any StoreReminder) throws { removed.append(reminder as! FakeReminder) }

    func commit() throws {
        for reminder in staged {
            reminder.saved = reminder.fields
            if !items.contains(where: { $0 === reminder }) { items.append(reminder) }
        }
        items.removeAll { item in removed.contains { $0 === item } }
        (staged, removed) = ([], [])
        notice.yield()
    }

    func discard() {
        for item in items { item.fields = item.saved }
        (staged, removed) = ([], [])
    }
}

nonisolated final class FakeReminderList: StoreReminderList {
    let id: String
    let name: String
    var hex = "#336699"
    var allowsChanges = true
    var accountID = "icloud"
    var accountName = "iCloud"

    init(_ id: String, _ name: String) {
        self.id = id
        self.name = name
    }
}

nonisolated final class FakeReminder: StoreReminder {
    struct Fields {
        var home: (any StoreReminderList)?
        var name = ""
        var text: String?
        var link: URL?
        var due: DateComponents?
        var zone: TimeZone?
        var priority = 0
        var completionDate: Date?
        var rules: [EKRecurrenceRule] = []
        var alarms: [EKAlarm] = []

        var isCompleted: Bool { completionDate != nil }
    }

    let localID: String
    var fields = Fields()
    /// Committed state visible to queries.
    var saved = Fields()

    init(_ localID: String) { self.localID = localID }

    /// Creates a reminder due on the given day in January 2027, optionally at `hour` in America/New_York.
    init(
        _ localID: String, _ name: String, in list: FakeReminderList, day: Int? = nil,
        hour: Int? = nil
    ) {
        self.localID = localID
        fields.home = list
        fields.name = name
        if let day {
            fields.zone = hour == nil ? nil : TimeZone(identifier: "America/New_York")
            fields.due = DateComponents(
                calendar: Calendar(identifier: .gregorian), timeZone: fields.zone, year: 2027,
                month: 1, day: day, hour: hour, minute: hour.map { _ in 0 })
        }
    }

    var completionDate: Date? { fields.completionDate }
    var home: (any StoreReminderList)? {
        get { fields.home }
        set { fields.home = newValue }
    }
    var name: String {
        get { fields.name }
        set { fields.name = newValue }
    }
    var text: String? {
        get { fields.text }
        set { fields.text = newValue }
    }
    var link: URL? {
        get { fields.link }
        set { fields.link = newValue }
    }
    var dueDateComponents: DateComponents? {
        get { fields.due }
        set { fields.due = newValue }
    }
    var zone: TimeZone? {
        get { fields.zone }
        set { fields.zone = newValue }
    }
    var priority: Int {
        get { fields.priority }
        set { fields.priority = newValue }
    }
    var isCompleted: Bool {
        get { fields.isCompleted }
        set { fields.completionDate = newValue ? Date() : nil }
    }
    var rules: [EKRecurrenceRule] {
        get { fields.rules }
        set { fields.rules = newValue }
    }
    var alarms: [EKAlarm]? { fields.alarms }
    func addAlarm(_ alarm: EKAlarm) { fields.alarms.append(alarm) }
    func removeAlarm(_ alarm: EKAlarm) { fields.alarms.removeAll { $0 === alarm } }
}
