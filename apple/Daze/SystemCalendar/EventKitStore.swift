import CoreGraphics
import DazeFFI
import EventKit
import Synchronization

/// Live `EventStore` backed by `EKEventStore`. Creating it and checking access never prompt the user.
///
/// `EKEventStore` is thread-safe, but its returned objects are not; `SystemCalendarBridge`
/// serializes access.
nonisolated final class EventKitStore: EventStore, @unchecked Sendable {
    private let current = Mutex(EKEventStore())
    private var store: EKEventStore { current.withLock { $0 } }
    private let record = AccessRecord {
        SystemAccess(EKEventStore.authorizationStatus(for: .event))
    }

    var access: SystemAccess { record.access }

    func requestAccess() async {
        // Refusal is reflected in `access`, not treated as a thrown error.
        if (try? await store.requestFullAccessToEvents()) == true { record.allow() }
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

    func fetch() { store.refreshSourcesIfNecessary() }

    var accounts: [any StoreAccount] { store.sources }

    func events(in calendars: [any StoreCalendar], from start: Date, to end: Date) -> [any StoreEvent] {
        let calendars = calendars.compactMap { $0 as? EKCalendar }
        // Passing an empty array to EventKit searches all calendars across all accounts.
        guard !calendars.isEmpty else { return [] }
        return store.events(
            matching: store.predicateForEvents(withStart: start, end: end, calendars: calendars))
    }

    func events(withExternalID id: String) -> [any StoreEvent] {
        store.calendarItems(withExternalIdentifier: id).compactMap { $0 as? EKEvent }
    }

    func event(withLocalID id: String) -> (any StoreEvent)? {
        store.calendarItem(withIdentifier: id) as? EKEvent
    }

    func makeEvent() -> any StoreEvent { EKEvent(eventStore: store) }

    func makeCalendar(in account: any StoreAccount) throws -> any StoreCalendar {
        let calendar = EKCalendar(for: .event, eventStore: store)
        calendar.source = try cast(account)
        return calendar
    }

    func save(_ event: any StoreEvent, span: EKSpan) throws {
        try Self.ignoringNothingToDo { try store.save(cast(event), span: span, commit: false) }
    }

    func remove(_ event: any StoreEvent, span: EKSpan) throws {
        try store.remove(cast(event), span: span, commit: false)
    }

    func save(_ calendar: any StoreCalendar) throws {
        try Self.ignoringNothingToDo { try store.saveCalendar(cast(calendar), commit: false) }
    }

    func remove(_ calendar: any StoreCalendar) throws {
        try store.removeCalendar(cast(calendar), commit: false)
    }

    func commit() throws { try store.commit() }
    func discard() { store.reset() }

    private func cast<Object>(_ object: Any) throws -> Object {
        guard let object = object as? Object else { throw SystemCalendarError.NotFound }
        return object
    }

    /// EventKit returns false with a nil error when saving an unchanged object, which Swift bridges
    /// as `_GenericObjCError`.
    private static func ignoringNothingToDo(_ save: () throws -> Void) throws {
        do {
            try save()
        } catch let error as NSError where error.domain == "Foundation._GenericObjCError" {}
    }
}

nonisolated extension EKSource: StoreAccount {
    var kind: EKSourceType { sourceType }
    var name: String { title }
    var isDelegated: Bool { isDelegate }
    var eventCalendars: [any StoreCalendar] { Array(calendars(for: .event)) }
}

nonisolated extension EKCalendar: StoreCalendar {
    var id: String { calendarIdentifier }
    var name: String {
        get { title }
        set { title = newValue }
    }
    var hex: String {
        get { CalendarColor.hex(of: cgColor) }
        set {
            let color = RGB(hex: newValue)
            cgColor = CGColor(srgbRed: color.red, green: color.green, blue: color.blue, alpha: 1)
        }
    }
    var allowsChanges: Bool { allowsContentModifications }
    var isFixed: Bool { isImmutable }
    var isFeed: Bool { isSubscribed }
    var hasBirthdays: Bool { type == .birthday }
    var supportsFreeAndBusy: Bool { supportedEventAvailabilities.isSuperset(of: [.busy, .free]) }
}

nonisolated extension EKEvent: StoreEvent {
    var localID: String { calendarItemIdentifier }
    var externalID: String? { calendarItemExternalIdentifier }
    var scheduledStart: Date? { occurrenceDate }
    var wasChangedAlone: Bool { isDetached }
    var createdAt: Date? { creationDate }
    var modifiedAt: Date? { lastModifiedDate }
    var host: (any StorePerson)? { organizer }
    var guests: [any StorePerson] { attendees ?? [] }

    var home: (any StoreCalendar)? {
        get { calendar }
        set { calendar = newValue as? EKCalendar }
    }
    var name: String {
        get { title ?? "" }
        set { title = newValue }
    }
    var place: String? {
        get { location }
        set { location = newValue }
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
    var start: Date {
        get { startDate }
        set { startDate = newValue }
    }
    var end: Date {
        get { endDate }
        set { endDate = newValue }
    }
    var rules: [EKRecurrenceRule] {
        get { recurrenceRules ?? [] }
        set { recurrenceRules = newValue.isEmpty ? nil : newValue }
    }
}

nonisolated extension EKParticipant: StorePerson {}

nonisolated extension CalendarColor {
    static func hex(of color: CGColor) -> String {
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
            let parts = color.converted(to: space, intent: .defaultIntent, options: nil)?.components,
            parts.count >= 3
        else { return RGB.gray.hex }
        return hex(red: parts[0], green: parts[1], blue: parts[2])
    }
}

nonisolated extension RGB {
    fileprivate var hex: String { CalendarColor.hex(red: red, green: green, blue: blue) }
}
