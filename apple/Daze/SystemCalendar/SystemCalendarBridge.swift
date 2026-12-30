import DazeFFI
import EventKit

/// Gives the engine the iCloud calendars of the system's calendar store. It finds things,
/// copies fields and forwards calls; what any of it means is decided in the engine.
///
/// The engine calls this on its own threads.
nonisolated final class SystemCalendarBridge: SystemCalendarStore {
    let store: any EventStore
    private let turn = NSLock()

    init(store: any EventStore) {
        self.store = store
    }

    func access() -> SystemAccess { store.access }

    func calendars() throws -> [SystemCalendar]? {
        try call {
            let accounts = iCloudAccounts
            return accounts.isEmpty
                ? nil : accounts.flatMap(\.eventCalendars).map { SystemCalendar($0) }
        }
    }

    func occurrences(calendarIds: [String], startMs: Int64, endMs: Int64) throws -> [SystemEvent] {
        try call {
            let calendars = iCloudCalendars.filter { calendarIds.contains($0.id) }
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

    /// EventKit has no mark for iCloud: it is a CalDAV account that the system names "iCloud".
    /// A Google account is one too, under its own name. An iCloud account whose description
    /// the person edited isn't recognized.
    static func isICloud(_ account: any StoreAccount) -> Bool {
        [.calDAV, .mobileMe].contains(account.kind) && !account.isDelegated
            && account.name.caseInsensitiveCompare("iCloud") == .orderedSame
    }

    private var iCloudAccounts: [any StoreAccount] { store.accounts.filter(Self.isICloud) }
    private var iCloudCalendars: [any StoreCalendar] { iCloudAccounts.flatMap(\.eventCalendars) }

    private func calendar(_ id: String) throws -> any StoreCalendar {
        guard let calendar = iCloudCalendars.first(where: { $0.id == id }) else {
            throw SystemCalendarError.NotFound
        }
        return calendar
    }

    /// EventKit can't be asked for one occurrence, only for what is around a time.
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
            // The times last: the store reads them in the light of the other two.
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

    /// Makes one call at a time, and only with access.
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
