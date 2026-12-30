import DazeFFI
import Foundation

/// Where an open detail popover hangs from.
nonisolated struct DetailPresentation: Equatable, Sendable {
    enum Anchor: Equatable, Sendable {
        /// The event's chip in the calendar. An event that crosses weeks has a chip in each,
        /// so this names the week by its first day. A chip in the all-day section goes by the
        /// first day on screen.
        case chip(week: Day)
        /// Its block in the time grid on one day.
        case block(day: Day)
        /// Its row in the "+N more" list of a day.
        case list(day: Day)
        /// Its row in today's agenda, where it opens in place.
        case agenda
    }

    var occurrenceID: String
    var anchor: Anchor
}

/// A request to show the event editor.
nonisolated struct EditorRequest: Identifiable, Sendable {
    let id = UUID()
    /// What the editor starts from. `draft.eventId` is nil for a new event.
    var draft: EventDraft
    /// What an existing event has beyond the draft, such as guests.
    var existing: EventForm.Existing?
    /// The event already repeats, so saving has to ask for a scope.
    var isRecurring = false
}

/// Commands on events. Anything that touches a repeating event asks for a scope first.
extension AppModel {
    // MARK: Creating

    /// Opens the editor on a new event. With no day it uses the selected day, then today.
    func createEvent(on day: Day? = nil, allDay: Bool = false) {
        let context = clock.context
        let day = day ?? selectedDay ?? (visibleDays.contains(clock.today) ? clock.today : focusedDay)
        if allDay {
            createEvent(from: context.start(of: day), to: context.start(of: day + 1), allDay: true)
            return
        }
        // Today starts at the next full hour, any other day at 9:00.
        let nextHour = context.calendar.component(.hour, from: clock.now()) + 1
        let hour = day == clock.today ? min(nextHour, 23) : 9
        createEvent(from: context.date(on: day, hour: hour), to: nil, allDay: false)
    }

    /// Opens the editor for a new event at a given time. When `end` is nil, uses the default
    /// event duration from app settings.
    func createEvent(from start: Date, to end: Date?, allDay: Bool) {
        closePopovers()
        selectedOccurrenceID = nil
        let (startMs, endMs) = (start.ms, end?.ms)
        Task {
            let draft = await perform(.createEvent) { engine in
                let end =
                    try endMs ?? startMs + Int64(engine.appSettings().defaultEventMinutes) * 60_000
                return try engine.draftForNewEvent(startMs: startMs, endMs: end, allDay: allDay)
            }
            if let draft { editorRequest = EditorRequest(draft: draft) }
        }
    }

    // MARK: Opening

    func select(_ occurrence: OccurrenceView, on day: Day? = nil) {
        selectedOccurrenceID = occurrence.id
        selectedDay = day ?? occurrence.days(in: clock.context).lowerBound
    }

    /// Handles a click on an event's chip or list row: the first click selects it and opens
    /// its details, a double-click opens the editor. The details wait a moment so that a
    /// double-click doesn't flash them.
    func click(
        _ occurrence: OccurrenceView, count: Int, on day: Day, anchor: DetailPresentation.Anchor
    ) {
        pendingClick?.cancel()
        select(occurrence, on: day)
        if count > 1, occurrence.canEdit {
            edit(occurrence)
            return
        }
        let id = occurrence.id
        // A click on the event that is open closes it.
        if openDetail == DetailPresentation(occurrenceID: id, anchor: anchor) {
            openDetail = nil
            return
        }
        pendingClick = Task {
            try? await Task.sleep(for: .milliseconds(180))
            guard !Task.isCancelled else { return }
            openDetail = DetailPresentation(occurrenceID: id, anchor: anchor)
        }
    }

    /// Handles a click on empty space in a day.
    func click(day: Day, count: Int) {
        closePopovers()
        selectedOccurrenceID = nil
        selectedDay = day
        if count > 1 { createEvent(on: day, allDay: true) }
    }

    /// Handles a click on empty space in the time grid. A double-click makes an event of the
    /// default length, from the quarter hour under the pointer.
    func click(_ point: GridPoint, count: Int) {
        click(day: point.day, count: 1)
        guard count > 1 else { return }
        let start = WallSpan.minutes(at: point.day, minute: TimeDrag.snappedDown(point.minute))
        let span = WallSpan(start: start, end: start + TimeDrag.step)
        createEvent(from: clock.context.instants(of: span).lowerBound, to: nil, allDay: false)
    }

    /// Opens the detail popover on the selected event, wherever the current view draws it.
    func openSelectedEvent() {
        guard let occurrence = selectedOccurrence else { return }
        let context = clock.context
        let item = LayoutItem(occurrence, in: context)
        // An event can start before the first day on screen.
        let first = max(item.days.lowerBound, visibleDays.lowerBound)
        let anchor: DetailPresentation.Anchor
        if viewMode == .month {
            let day = selectedDay.map { item.days.contains($0) ? max($0, first) : first } ?? first
            anchor = .chip(week: context.startOfWeek(containing: day))
        } else if item.isBar {
            anchor = .chip(week: visibleDays.lowerBound)
        } else {
            anchor = .block(day: first)
        }
        openDetail = DetailPresentation(occurrenceID: occurrence.id, anchor: anchor)
    }

    /// The keyboard can open an event that didn't fit in its row of chips. Its popover then
    /// hangs from the day's full list, which has to open first.
    func openInListIfHidden(in row: WeekLayout, showing fitted: WeekLayout.Fitted) {
        guard let detail = openDetail, detail.anchor == .chip(week: row.start),
            !fitted.segments.contains(where: { $0.id == detail.occurrenceID }),
            let segment = row.segments.first(where: { $0.id == detail.occurrenceID }),
            let column = segment.columns.first(where: { fitted.hiddenCounts[$0] > 0 })
        else { return }
        let day = row.start + column
        openDetail = nil
        openDayList = day
        pendingClick = Task {
            try? await Task.sleep(for: .milliseconds(350))
            guard !Task.isCancelled, openDayList == day else { return }
            openDetail = DetailPresentation(
                occurrenceID: detail.occurrenceID, anchor: .list(day: day))
        }
    }

    /// Opens the editor on an existing event. Does nothing when it can't be edited.
    func edit(_ occurrence: OccurrenceView) {
        guard occurrence.canEdit else { return }
        closePopovers()
        let (eventID, key) = (occurrence.eventId, occurrence.key)
        let isRecurring = occurrence.isRecurring
        Task {
            let request = await perform(.openEvent) {
                EditorRequest(
                    draft: try $0.draftForEditing(eventId: eventID, key: key),
                    existing: EventForm.Existing(
                        detail: try $0.eventDetail(eventId: eventID, key: key),
                        more: try $0.eventMore(eventId: eventID, key: key)),
                    isRecurring: isRecurring)
            }
            if let request { editorRequest = request }
        }
    }

    /// Closes the editor, after a question when something was typed in it.
    func cancelEditing() {
        guard let form = editorForm, !form.isSaving else { return }
        if form.isChanged { asksToDiscard = true } else { editorRequest = nil }
    }

    // MARK: Changing

    /// Asks which occurrences to delete, or for confirmation when the event doesn't repeat,
    /// then deletes.
    func delete(_ occurrence: OccurrenceView) {
        guard occurrence.canEdit else { return }
        closePopovers()
        let (eventID, key) = (occurrence.eventId, occurrence.key)
        Task {
            guard
                let scope = await scopePrompter.scope(
                    for: .delete, title: occurrence.displayTitle,
                    isRecurring: occurrence.isRecurring)
            else { return }
            await perform(.deleteEvent) {
                try $0.deleteEvent(eventId: eventID, key: key, scope: scope)
            }
        }
    }

    /// Answers an invitation. For a repeating event it asks whether that is for one event or
    /// all of them; Google has no answer for this and the following ones.
    func reply(_ reply: RsvpView, to occurrence: OccurrenceView) async {
        guard occurrence.canEdit else { return }
        // The question appears on the window, beneath an open popover.
        if occurrence.isRecurring { closePopovers() }
        guard
            let scope = await scopePrompter.scope(
                for: .reply, title: occurrence.displayTitle, isRecurring: occurrence.isRecurring,
                scopes: [.thisEvent, .allEvents])
        else { return }
        let (eventID, key) = (occurrence.eventId, occurrence.key)
        await perform(.reply) {
            try $0.replyToInvitation(
                eventId: eventID, key: key, scope: scope, reply: reply, comment: nil)
        }
    }

    /// Moves or resizes an occurrence, asking for a scope when it repeats. Returns whether
    /// the change was made, so a drag can put the event back when it wasn't.
    @discardableResult
    func shift(
        _ occurrence: OccurrenceView, startBy startMinutes: Int, endBy endMinutes: Int
    ) async -> Bool {
        guard occurrence.canEdit, startMinutes != 0 || endMinutes != 0 else { return false }
        guard
            let scope = await scopePrompter.scope(
                for: .move, title: occurrence.displayTitle, isRecurring: occurrence.isRecurring)
        else { return false }
        let (eventID, key) = (occurrence.eventId, occurrence.key)
        return await perform(.saveEvent) {
            try $0.shiftOccurrence(
                eventId: eventID, key: key, startDeltaMinutes: Int64(startMinutes),
                endDeltaMinutes: Int64(endMinutes), scope: scope)
        } != nil
    }
}
