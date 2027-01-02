#if DEBUG
    import DazeFFI
    import Foundation

    nonisolated extension SampleEngine {
        /// Event IDs whose changes triggered attendee email notifications, recorded for tests.
        var emailed: [String] { read { $0.emailed } }

        func saveNotice(draft: EventDraft, extras: EventExtras, scope: EditScope) throws
            -> NoticeView?
        {
            try read { state in
                let invites = extras.guests?.isEmpty == false
                let existing = try draft.eventId.map(state.event)
                return existing.flatMap { state.notice($0, isDeletion: false) }
                    ?? (invites ? NoticeView(audience: .guests, isOptional: true) : nil)
            }
        }

        func shiftNotice(eventId: String, key: String, scope: EditScope) throws -> NoticeView? {
            try read { $0.notice(try $0.event(eventId), isDeletion: false) }
        }

        func deleteNotice(eventId: String, key: String, scope: EditScope) throws -> NoticeView? {
            try read { $0.notice(try $0.event(eventId), isDeletion: true) }
        }

        func copyWithoutGuests(eventId: String, key: String, scope: EditScope, replaces: Bool)
            throws -> EventCopyView
        {
            let copy = try change(events: true, alerts: true) { state in
                guard let day = Day(key: key) else { throw DazeError.NotFound(message: key) }
                var copy = state.events[try state.editableIndex(eventId)]
                copy.id = state.makeID("event")
                copy.attendees = []
                copy.rsvp = nil
                if scope == .thisEvent {
                    copy.repeats = .none
                    copy.start = day
                    copy.excluded = []
                }
                copy.seriesID = nil
                state.events.append(copy)
                return EventCopyView(eventId: copy.id, key: key)
            }
            if replaces {
                try deleteEvent(eventId: eventId, key: key, scope: scope, notifyGuests: false)
            }
            return copy
        }
    }

    nonisolated extension SampleEngine.State {
        /// Google calendars are the only sample calendars with guests. A guest's edits stay local
        /// and do not notify other attendees.
        fileprivate func notice(_ event: SampleEvent, isDeletion: Bool) -> NoticeView? {
            guard !event.attendees.allSatisfy(\.isSelf) else { return nil }
            let isOwn = event.attendees.contains { $0.isSelf && $0.isOrganizer }
            if isOwn { return NoticeView(audience: .guests, isOptional: true) }
            return isDeletion ? NoticeView(audience: .organizer, isOptional: true) : nil
        }
    }
#endif
