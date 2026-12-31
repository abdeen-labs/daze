import DazeFFI
import EventKit

/// Bridges EventKit iCloud calendars and the system birthdays calendar to the Rust engine.
/// Invoked from engine worker threads.
nonisolated final class SystemCalendarBridge: SystemCalendarStore {
    let store: any EventStore
    private let turn = NSLock()

    init(store: any EventStore) {
        self.store = store
    }

    func access() -> SystemAccess { store.access }

    /// Reconnects the store after access is granted at runtime. See `EventStore.reconnect()`.
    func reconnect() { turn.withLock { store.reconnect() } }

    func calendars() throws -> [SystemCalendar]? {
        try call {
            let calendars = shownCalendars
            return calendars.isEmpty && iCloudAccounts.isEmpty
                ? nil : calendars.map { SystemCalendar($0) }
        }
    }

    /// Returns whether an iCloud calendar account is present. Unlike `calendars()`, this excludes
    /// the system birthdays calendar, which exists even without an iCloud account.
    func hasICloudAccount() throws -> Bool {
        try call { !iCloudAccounts.isEmpty }
    }

    func occurrences(calendarIds: [String], startMs: Int64, endMs: Int64) throws -> [SystemEvent] {
        try call {
            let calendars = shownCalendars.filter { calendarIds.contains($0.id) }
            guard !calendars.isEmpty else { return [] }
            return store.events(in: calendars, from: Date(ms: startMs), to: Date(ms: endMs))
                .compactMap { SystemEvent($0) }
        }
    }

    func findByExternalId(externalId: String) throws -> [SystemEvent] {
        try call { store.events(withExternalID: externalId).compactMap { SystemEvent($0) } }
    }

    func findByLocalId(localId: String) throws -> SystemEvent? {
        try call { store.event(withLocalID: localId).flatMap { SystemEvent($0) } }
    }

    func save(edits: [SystemEdit]) throws -> [SystemEvent] {
        try call {
            let events = try edits.map { edit in
                try edit.target.map(find) ?? store.makeEvent()
            }
            return try transaction {
                for (event, edit) in zip(events, edits) {
                    for change in edit.changes { try apply(change, to: event) }
                    try store.save(event, span: EKSpan(edit.span))
                }
                try store.commit()
                return try events.map { event in
                    guard let saved = SystemEvent(event) else { throw SystemCalendarError.NotFound }
                    return saved
                }
            }
        }
    }

    func remove(removals: [SystemRemoval]) throws {
        try call {
            let events = try removals.map { try find($0.target) }
            try transaction {
                for (event, removal) in zip(events, removals) {
                    try store.remove(event, span: EKSpan(removal.span))
                }
                try store.commit()
            }
        }
    }

    func createCalendar(title: String, color: String) throws -> SystemCalendar {
        try call {
            guard let account = iCloudAccounts.first else { throw SystemCalendarError.NotFound }
            let calendar = try store.makeCalendar(in: account)
            calendar.name = title
            calendar.hex = color
            try transaction {
                try store.save(calendar)
                try store.commit()
            }
            return SystemCalendar(calendar)
        }
    }

    func updateCalendar(id: String, title: String?, color: String?) throws {
        try call {
            let calendar = try calendar(id)
            try transaction {
                if let title { calendar.name = title }
                if let color { calendar.hex = color }
                try store.save(calendar)
                try store.commit()
            }
        }
    }

    func removeCalendar(id: String) throws {
        try call {
            let calendar = try calendar(id)
            try transaction {
                try store.remove(calendar)
                try store.commit()
            }
        }
    }

    // MARK: Finding

    /// EventKit has no dedicated flag for iCloud; it appears as a non-delegated CalDAV/MobileMe
    /// account named "iCloud". Accounts whose description the user renamed are not matched.
    static func isICloud(_ account: any StoreAccount) -> Bool {
        [.calDAV, .mobileMe].contains(account.kind) && !account.isDelegated
            && account.name.caseInsensitiveCompare("iCloud") == .orderedSame
    }

    private var iCloudAccounts: [any StoreAccount] { store.accounts.filter(Self.isICloud) }
    private var iCloudCalendars: [any StoreCalendar] { iCloudAccounts.flatMap(\.eventCalendars) }
    private var shownCalendars: [any StoreCalendar] {
        iCloudCalendars + store.accounts.flatMap(\.eventCalendars).filter(\.hasBirthdays)
    }

    /// Looks up a mutable iCloud calendar by ID, excluding the read-only birthdays calendar.
    private func calendar(_ id: String) throws -> any StoreCalendar {
        guard let calendar = iCloudCalendars.first(where: { $0.id == id }) else {
            throw SystemCalendarError.NotFound
        }
        return calendar
    }

    /// EventKit cannot fetch a single occurrence directly; query a small window around its time.
    private func find(_ target: SystemEventRef) throws -> any StoreEvent {
        let (start, end) = (Date(ms: target.startMs), Date(ms: target.endMs))
        let around = store.events(
            in: [try calendar(target.calendarId)], from: start.addingTimeInterval(-60),
            to: max(start, end).addingTimeInterval(60))
        let event = around.first { event in
            guard let now = SystemEvent(event)?.reference else { return false }
            return now.localId == target.localId && now.calendarId == target.calendarId
                && now.occurrenceMs == target.occurrenceMs
        }
        guard let event else { throw SystemCalendarError.NotFound }
        return event
    }

    // MARK: Changing

    private func apply(_ change: SystemChange, to event: any StoreEvent) throws {
        switch change {
        case .calendar(let id): event.home = try calendar(id)
        case .title(let text): event.name = text
        case .location(let text): event.place = text
        case .notes(let text): event.text = text
        case .url(let text):
            event.link = try text.map { text in
                guard let url = URL(string: text) else {
                    throw SystemCalendarError.Refused(message: "not a URL")
                }
                return url
            }
        case .time(let startMs, let endMs, let allDay, let timeZone):
            let zone = try timeZone.map { name in
                guard let zone = TimeZone(identifier: name) else {
                    throw SystemCalendarError.Refused(message: "unknown time zone")
                }
                return zone
            }
            // Assign start/end after isAllDay and timeZone, which affect how EventKit interprets them.
            event.isAllDay = allDay
            event.zone = zone
            event.start = Date(ms: startMs)
            event.end = Date(ms: endMs)
        case .availability(let isFree): event.availability = isFree ? .free : .busy
        case .rule(let rule): event.rules = rule.map { [EKRecurrenceRule($0)] } ?? []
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

    /// Serializes EventKit calls and requires full calendar access.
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
