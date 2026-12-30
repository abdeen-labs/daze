import DazeFFI
import EventKit

/// The part of `EKEventStore` that Daze uses, so tests can stand in for the real one. The
/// types below cover what EventKit's own classes don't let a test create.
nonisolated protocol EventStore: Sendable {
    var access: SystemAccess { get }
    /// Shows the system's request for access, if the person hasn't answered it before.
    func requestAccess() async
    /// Yields when anything may have changed, access included.
    var changes: AsyncStream<Void> { get }

    /// Every account of the calendar app, not only iCloud.
    var accounts: [any StoreAccount] { get }
    /// In no particular order.
    func events(in calendars: [any StoreCalendar], from start: Date, to end: Date) -> [any StoreEvent]
    func events(withExternalID id: String) -> [any StoreEvent]
    func event(withLocalID id: String) -> (any StoreEvent)?
    func makeEvent() -> any StoreEvent
    func makeCalendar(in account: any StoreAccount) throws -> any StoreCalendar

    // Nothing is kept until `commit`. `discard` drops what wasn't, and every object with it.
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
    /// Another person's account, which they let this one see.
    var isDelegated: Bool { get }
    var eventCalendars: [any StoreCalendar] { get }
}

nonisolated protocol StoreCalendar: AnyObject {
    var id: String { get }
    var name: String { get set }
    /// `#RRGGBB`.
    var hex: String { get set }
    var allowsChanges: Bool { get }
    var isFixed: Bool { get }
    var isFeed: Bool { get }
    var supportsFreeAndBusy: Bool { get }
}

/// An event's fields in EventKit's own terms.
nonisolated protocol StoreEvent: AnyObject {
    var localID: String { get }
    var externalID: String? { get }
    /// Where its rule put it. Doesn't move with the occurrence.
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
