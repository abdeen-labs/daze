import DazeFFI
import EventKit

// Conversions between EventKit types and engine FFI records.

nonisolated extension SystemAccess {
    init(_ status: EKAuthorizationStatus) {
        self =
            switch status {
            case .notDetermined: .notDetermined
            case .restricted: .restricted
            case .denied: .denied
            case .writeOnly: .writeOnly
            case .fullAccess: .full
            @unknown default: .denied
            }
    }
}

nonisolated extension SystemCalendarError {
    /// Stores only the error domain and code to avoid leaking EventKit event titles.
    init(_ error: any Error) {
        let error = error as NSError
        let message = "\(error.domain) \(error.code)"
        guard error.domain == EKErrorDomain, let code = EKError.Code(rawValue: error.code) else {
            self = .Failed(message: message)
            return
        }
        self =
            switch code {
            case .eventStoreNotAuthorized: .NoAccess
            case .eventNotMutable, .calendarReadOnly, .calendarIsImmutable, .invitesCannotBeMoved,
                .sourceDoesNotAllowCalendarAddDelete, .calendarDoesNotAllowEvents,
                .sourceDoesNotAllowEvents, .calendarDoesNotAllowReminders,
                .sourceDoesNotAllowReminders:
                .ReadOnly(message: message)
            case .startDateCollidesWithOtherOccurrence, .durationGreaterThanRecurrence,
                .datesInverted, .noStartDate, .noEndDate, .startDateTooFarInFuture,
                .recurringReminderRequiresDueDate, .priorityIsInvalid, .sourceMismatch:
                .Refused(message: message)
            default: .Failed(message: message)
            }
    }
}

nonisolated extension SystemCalendar {
    init(_ calendar: any StoreCalendar) {
        self.init(
            id: calendar.id, title: calendar.name, account: calendar.accountName, color: calendar.hex,
            allowsChanges: calendar.allowsChanges, isImmutable: calendar.isFixed,
            isSubscribed: calendar.isFeed, supportsAvailability: calendar.supportsFreeAndBusy,
            isBirthdays: calendar.hasBirthdays)
    }
}

nonisolated extension SystemEvent {
    /// Returns nil if the event was deleted while being read.
    init?(_ event: any StoreEvent) {
        guard let calendar = event.home else { return nil }
        self.init(
            reference: SystemEventRef(
                calendarId: calendar.id, localId: event.localID,
                occurrenceMs: (event.scheduledStart ?? event.start).ms, startMs: event.start.ms,
                endMs: event.end.ms),
            externalId: event.externalID, isDetached: event.wasChangedAlone,
            isBirthday: calendar.hasBirthdays, title: event.name, location: event.place, notes: event.text, url: event.link?.absoluteString,
            allDay: event.isAllDay, timeZone: event.zone?.identifier,
            availability: SystemAvailability(event.availability),
            isCanceled: event.status == .canceled, isTentative: event.status == .tentative,
            organizer: event.host.map { SystemPerson($0) },
            attendees: event.guests.map { SystemAttendee($0) },
            rules: event.rules.map { SystemRule($0) }, createdMs: event.createdAt?.ms,
            modifiedMs: event.modifiedAt?.ms)
    }
}

nonisolated extension SystemAvailability {
    init(_ availability: EKEventAvailability) {
        self =
            switch availability {
            case .notSupported: .notSupported
            case .busy: .busy
            case .free: .free
            case .tentative: .tentative
            case .unavailable: .unavailable
            @unknown default: .busy
            }
    }
}

nonisolated extension SystemPerson {
    init(_ person: any StorePerson) {
        self.init(name: person.name, url: person.url.absoluteString)
    }
}

nonisolated extension SystemAttendee {
    init(_ person: any StorePerson) {
        self.init(
            person: SystemPerson(person), reply: SystemReply(person.participantStatus),
            isCurrentUser: person.isCurrentUser, isOptional: person.participantRole == .optional,
            isResource: [.room, .resource].contains(person.participantType))
    }
}

nonisolated extension SystemReply {
    init(_ status: EKParticipantStatus) {
        self =
            switch status {
            case .unknown: .unknown
            case .pending: .pending
            case .accepted: .accepted
            case .declined: .declined
            case .tentative: .tentative
            case .delegated: .delegated
            case .completed: .completed
            case .inProcess: .inProcess
            @unknown default: .unknown
            }
    }
}

nonisolated extension SystemRule {
    init(_ rule: EKRecurrenceRule) {
        func numbers(_ values: [NSNumber]?) -> [Int32] { (values ?? []).map(\.int32Value) }
        let end: SystemRuleEnd =
            if let last = rule.recurrenceEnd?.endDate {
                .until(ms: last.ms)
            } else if let count = rule.recurrenceEnd?.occurrenceCount, count > 0 {
                .count(count: UInt32(clamping: count))
            } else {
                .never
            }
        self.init(
            frequency: SystemFrequency(rule.frequency), interval: UInt32(clamping: rule.interval),
            daysOfWeek: (rule.daysOfTheWeek ?? []).map {
                SystemWeekday(
                    weekday: UInt8(clamping: $0.dayOfTheWeek.rawValue),
                    weekNumber: Int32(clamping: $0.weekNumber))
            },
            daysOfMonth: numbers(rule.daysOfTheMonth), monthsOfYear: numbers(rule.monthsOfTheYear),
            weeksOfYear: numbers(rule.weeksOfTheYear), daysOfYear: numbers(rule.daysOfTheYear),
            setPositions: numbers(rule.setPositions),
            firstDayOfWeek: UInt8(clamping: rule.firstDayOfTheWeek), end: end)
    }
}

nonisolated extension SystemFrequency {
    init(_ frequency: EKRecurrenceFrequency) {
        self =
            switch frequency {
            case .daily: .daily
            case .weekly: .weekly
            case .monthly: .monthly
            case .yearly: .yearly
            @unknown default: .daily
            }
    }
}

nonisolated extension EKRecurrenceRule {
    convenience init(_ rule: SystemRule) {
        // EventKit expects nil rather than an empty array for omitted recurrence parts.
        func numbers(_ values: [Int32]) -> [NSNumber]? {
            values.isEmpty ? nil : values.map { NSNumber(value: $0) }
        }
        let frequency: EKRecurrenceFrequency =
            switch rule.frequency {
            case .daily: .daily
            case .weekly: .weekly
            case .monthly: .monthly
            case .yearly: .yearly
            }
        let end: EKRecurrenceEnd? =
            switch rule.end {
            case .never: nil
            case .count(let count): EKRecurrenceEnd(occurrenceCount: Int(count))
            case .until(let ms): EKRecurrenceEnd(end: Date(ms: ms))
            }
        let weekdays = rule.daysOfWeek.compactMap { day in
            EKWeekday(rawValue: Int(day.weekday)).map {
                EKRecurrenceDayOfWeek($0, weekNumber: Int(day.weekNumber))
            }
        }
        self.init(
            recurrenceWith: frequency, interval: max(1, Int(rule.interval)),
            daysOfTheWeek: weekdays.isEmpty ? nil : weekdays,
            daysOfTheMonth: numbers(rule.daysOfMonth), monthsOfTheYear: numbers(rule.monthsOfYear),
            weeksOfTheYear: numbers(rule.weeksOfYear), daysOfTheYear: numbers(rule.daysOfYear),
            setPositions: numbers(rule.setPositions), end: end)
    }
}

nonisolated extension EKSpan {
    init(_ span: SystemSpan) {
        self =
            switch span {
            case .thisEvent: .thisEvent
            case .futureEvents: .futureEvents
            }
    }
}
