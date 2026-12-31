import DazeFFI
import EventKit

/// Abstraction over `EKEventStore` so tests can substitute a fake store.
nonisolated protocol EventStore: Sendable {
    var access: SystemAccess { get }
    /// Prompts the user for calendar access if not yet determined.
    func requestAccess() async
    /// Reopens the store after access is granted; a store opened before authorization may continue
    /// returning empty results.
    func reconnect()
    /// Yields when calendar data or authorization may have changed.
    var changes: AsyncStream<Void> { get }
    /// Triggers a remote refresh for system calendar accounts; updates arrive via `changes`.
    func fetch()

    /// All accounts in the system calendar store, including those not displayed by Daze.
    var accounts: [any StoreAccount] { get }
    /// Returns matching events in unspecified order.
    func events(in calendars: [any StoreCalendar], from start: Date, to end: Date) -> [any StoreEvent]
    func events(withExternalID id: String) -> [any StoreEvent]
    func event(withLocalID id: String) -> (any StoreEvent)?
    func makeEvent() -> any StoreEvent
    func makeCalendar(in account: any StoreAccount) throws -> any StoreCalendar

    // Changes are staged until `commit()`; `discard()` drops staged edits and resets cached objects.
    func save(_ event: any StoreEvent, span: EKSpan) throws
    func remove(_ event: any StoreEvent, span: EKSpan) throws
    func save(_ calendar: any StoreCalendar) throws
    func remove(_ calendar: any StoreCalendar) throws
    func commit() throws
    func discard()
}

nonisolated protocol StoreAccount: AnyObject {
    var kind: EKSourceType { get }
    var name: String { get }
    /// Delegated account belonging to another user.
    var isDelegated: Bool { get }
    var eventCalendars: [any StoreCalendar] { get }
}

nonisolated protocol StoreCalendar: AnyObject {
    var id: String { get }
    var name: String { get set }
    var accountName: String { get }
    /// `#RRGGBB`.
    var hex: String { get set }
    var allowsChanges: Bool { get }
    var isFixed: Bool { get }
    var isFeed: Bool { get }
    var supportsFreeAndBusy: Bool { get }
    /// True for the system-managed Contacts birthdays calendar.
    var hasBirthdays: Bool { get }
}

/// Event fields exposed in EventKit's model.
nonisolated protocol StoreEvent: AnyObject {
    var localID: String { get }
    var externalID: String? { get }
    /// Original recurrence date; does not move when an occurrence is rescheduled.
    var scheduledStart: Date? { get }
    var wasChangedAlone: Bool { get }
    var status: EKEventStatus { get }
    var createdAt: Date? { get }
    var modifiedAt: Date? { get }
    var host: (any StorePerson)? { get }
    var guests: [any StorePerson] { get }

    var home: (any StoreCalendar)? { get set }
    var name: String { get set }
    var place: String? { get set }
    var text: String? { get set }
    var link: URL? { get set }
    var isAllDay: Bool { get set }
    /// Nil for a floating event.
    var zone: TimeZone? { get set }
    var start: Date { get set }
    var end: Date { get set }
    var availability: EKEventAvailability { get set }
    var rules: [EKRecurrenceRule] { get set }
}

nonisolated protocol StorePerson {
    var name: String? { get }
    var url: URL { get }
    var participantStatus: EKParticipantStatus { get }
    var participantRole: EKParticipantRole { get }
    var participantType: EKParticipantType { get }
    var isCurrentUser: Bool { get }
}
