#if DEBUG
    import DazeFFI
    import Foundation

    nonisolated extension SampleEngine {
        func moveEffects(eventId: String, key: String, destinationId: String) throws
            -> [MoveEffectView]
        {
            try read { state in
                let event = try state.event(eventId)
                let from = state.calendars[try state.calendarIndex(event.calendarID)]
                let to = state.calendars[try state.calendarIndex(destinationId)]
                guard from.source != to.source || from.accountName != to.accountName else {
                    return []
                }
                var effects: [MoveEffectView] = []
                if !event.attendees.isEmpty {
                    let isOwn = event.attendees.contains { $0.isSelf && $0.isOrganizer }
                    effects.append(
                        !isOwn
                            ? .leavesInvitation
                            : to.capabilities.guests ? .invitesAgain : .cancelsForGuests)
                }
                if event.color != nil && !to.capabilities.eventColors {
                    effects.append(.losesColor)
                }
                if !event.attachments.isEmpty && to.source != .google {
                    effects.append(.attachmentsInNotes)
                }
                return effects
            }
        }

        func mergeDestinations(calendarId: String) throws -> [String] {
            read { state in
                state.calendars.filter { $0.id != calendarId && $0.capabilities.editEvents }
                    .map(\.id)
            }
        }

        func merges() throws -> [MergeView] { read { $0.merges } }

        /// Simulates a brief delay, leaving events with attendees in place when moving across
        /// accounts.
        func mergeCalendar(calendarId: String, destinationId: String) async throws {
            try change(calendars: true) { state in
                _ = try state.calendarIndex(destinationId)
                let left = state.events.count { $0.calendarID == calendarId }
                state.merges.removeAll { $0.sourceId == calendarId }
                state.merges.append(
                    MergeView(
                        sourceId: calendarId, destinationId: destinationId, left: UInt32(left),
                        stuck: nil))
            }
            try await Task.sleep(for: .seconds(2))
            try change(calendars: true, events: true, alerts: true, settings: true) { state in
                guard let merge = state.merges.firstIndex(where: { $0.sourceId == calendarId })
                else { return }
                let source = try state.calendarIndex(calendarId)
                let from = state.calendars[source]
                let target = state.calendars[try state.calendarIndex(destinationId)]
                let isElsewhere =
                    from.source != target.source || from.accountName != target.accountName
                var staying: UInt32 = 0
                for index in state.events.indices where state.events[index].calendarID == calendarId {
                    if isElsewhere, !state.events[index].attendees.isEmpty {
                        staying += 1
                    } else {
                        state.events[index].calendarID = destinationId
                    }
                }
                guard staying == 0 else {
                    state.merges[merge].left = 0
                    state.merges[merge].stuck = StuckEventsView(withOthers: staying, unsupported: 0)
                    return
                }
                state.merges.remove(at: merge)
                state.calendars.remove(at: source)
            }
        }

        func stopMerging(calendarId: String) throws {
            change(calendars: true) { $0.merges.removeAll { $0.sourceId == calendarId } }
        }
    }
#endif
