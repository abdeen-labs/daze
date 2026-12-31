import DazeFFI
import EventKit
import Foundation

@testable import Daze

/// Stands in for EventKit's store, so that no test ever touches the real one. What was saved
/// or removed counts only after a commit. Use it from one thread at a time.
nonisolated final class FakeEventStore: EventStore, @unchecked Sendable {
    enum Call: Equatable {
        case save(String, EKSpan), remove(String, EKSpan), commit, discard
    }

    var access: SystemAccess
    /// Access level returned when permission is requested.
    var answer = SystemAccess.full
    private(set) var requests = 0
    /// Like EventKit, returns nothing after access is granted until it is reconnected.
    private var isStale = false
    private(set) var fetches = 0
    var accountList: [FakeAccount] = []
    var eventList: [FakeEvent] = []
    var calls: [Call] = []
    /// Thrown when the event with this name is saved.
    var failure: (name: String, error: any Error)?

    let changes: AsyncStream<Void>
    private let notice: AsyncStream<Void>.Continuation

    init(access: SystemAccess = .full, accounts: [FakeAccount] = []) {
        self.access = access
        accountList = accounts
        (changes, notice) = AsyncStream.makeStream(bufferingPolicy: .bufferingNewest(1))
    }

    /// Reports a change, as EventKit does whoever made it.
    func post() { notice.yield() }

    func requestAccess() async {
        requests += 1
        access = answer
        isStale = true
    }

    func reconnect() { isStale = access != .full }

    func fetch() { fetches += 1 }

    var accounts: [any StoreAccount] { isStale ? [] : accountList }

    func events(in calendars: [any StoreCalendar], from start: Date, to end: Date) -> [any StoreEvent] {
        let ids = calendars.map(\.id)
        return eventList.filter {
            ids.contains($0.home?.id ?? "") && $0.start < end && $0.end > start
        }
    }

    func events(withExternalID id: String) -> [any StoreEvent] {
        eventList.filter { $0.externalID == id }
    }

    func event(withLocalID id: String) -> (any StoreEvent)? {
        eventList.first { $0.localID == id }
    }

    func makeEvent() -> any StoreEvent { FakeEvent("new-\(eventList.count)") }

    func makeCalendar(in account: any StoreAccount) throws -> any StoreCalendar {
        let calendar = FakeCalendar("new", "")
        (account as? FakeAccount)?.calendars.append(calendar)
        return calendar
    }

    func save(_ event: any StoreEvent, span: EKSpan) throws {
        if let failure, failure.name == event.name { throw failure.error }
        calls.append(.save(event.localID, span))
        if let event = event as? FakeEvent, !eventList.contains(where: { $0 === event }) {
            eventList.append(event)
        }
    }

    func remove(_ event: any StoreEvent, span: EKSpan) throws {
        calls.append(.remove(event.localID, span))
        eventList.removeAll { $0 === event }
    }

    func save(_ calendar: any StoreCalendar) throws {}

    func remove(_ calendar: any StoreCalendar) throws {
        for account in accountList { account.calendars.removeAll { $0 === calendar } }
    }

    func commit() throws { calls.append(.commit) }
    func discard() { calls.append(.discard) }
}

nonisolated final class FakeAccount: StoreAccount {
    let kind: EKSourceType
    let name: String
    let isDelegated: Bool
    var calendars: [FakeCalendar]

    init(
        _ kind: EKSourceType, _ name: String, isDelegated: Bool = false,
        _ calendars: [FakeCalendar] = []
    ) {
        self.kind = kind
        self.name = name
        self.isDelegated = isDelegated
        self.calendars = calendars
        for calendar in calendars { calendar.accountName = name }
    }

    var eventCalendars: [any StoreCalendar] { calendars }
}

nonisolated final class FakeCalendar: StoreCalendar {
    let id: String
    var name: String
    var accountName = ""
    var hex = "#336699"
    var allowsChanges = true
    var isFixed = false
    var isFeed = false
    var supportsFreeAndBusy = true
    var hasBirthdays = false

    init(_ id: String, _ name: String) {
        self.id = id
        self.name = name
    }
}

nonisolated final class FakeEvent: StoreEvent {
    let localID: String
    var externalID: String?
    var scheduledStart: Date?
    var wasChangedAlone = false
    var status = EKEventStatus.none
    var createdAt: Date?
    var modifiedAt: Date?
    var host: (any StorePerson)?
    var guests: [any StorePerson] = []
    var home: (any StoreCalendar)?
    var name = ""
    var place: String?
    var text: String?
    var link: URL?
    var isAllDay = false
    var zone: TimeZone? = TimeZone(identifier: "America/New_York")
    var start = Date.distantPast
    var end = Date.distantPast
    var availability = EKEventAvailability.busy
    var rules: [EKRecurrenceRule] = []

    init(_ localID: String) {
        self.localID = localID
    }

    /// An hour long, on January 13, 2027 in New York unless `day` says otherwise.
    static func hour(
        _ localID: String, _ name: String, in calendar: FakeCalendar, day: Int = 13, at hour: Int
    ) -> FakeEvent {
        let event = FakeEvent(localID)
        event.externalID = "external-\(localID)"
        event.home = calendar
        event.name = name
        event.start = DateContext.test().date(on: Day(year: 2027, month: 1, day: day), hour: hour)
        event.end = event.start.addingTimeInterval(3600)
        event.scheduledStart = event.start
        return event
    }
}

nonisolated struct FakePerson: StorePerson {
    var name: String?
    var url: URL
    var participantStatus = EKParticipantStatus.accepted
    var participantRole = EKParticipantRole.required
    var participantType = EKParticipantType.person
    var isCurrentUser = false
}
