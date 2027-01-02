import DazeFFI
import Foundation

/// Anchor identifying which view presents the open detail popover.
nonisolated struct DetailPresentation: Hashable, Sendable {
    enum Anchor: Hashable, Sendable {
        /// Month chip (identified by the week's first day) or all-day bar (identified by the first
        /// visible day).
        case chip(week: Day)
        /// Time-grid event block on a specific day.
        case block(day: Day)
        /// Row inside a day's "+N more" overflow popover.
        case list(day: Day)
        /// Row in today's agenda panel, expanded inline.
        case agenda
    }

    var occurrenceID: String
    var anchor: Anchor
}

/// Payload for opening the event editor.
nonisolated struct EditorRequest: Identifiable, Sendable {
    let id = UUID()
    /// Initial draft values; `draft.eventId` is nil for a new event.
    var draft: EventDraft
    /// Additional existing-event metadata not stored on `EventDraft`, such as attendees.
    var existing: EventForm.Existing?
    /// Whether the event is recurring and requires an edit-scope prompt on save.
    var isRecurring = false
}

/// Event mutations and selection actions. Changes to recurring events prompt for an edit scope
/// first, and changes that notify attendees prompt for whether to send an email.
extension AppModel {
    // MARK: Creating

    /// Opens the editor for a new event, defaulting to `selectedDay`, then today, then `focusedDay`.
    func createEvent(on day: Day? = nil, allDay: Bool = false) {
        let context = clock.context
        let day = day ?? selectedDay ?? (visibleDays.contains(clock.today) ? clock.today : focusedDay)
        if allDay {
            createEvent(from: context.start(of: day), to: context.start(of: day + 1), allDay: true)
            return
        }
        // Default to the next whole hour for today, or 9:00 AM for other days.
        let nextHour = context.calendar.component(.hour, from: clock.now()) + 1
        let hour = day == clock.today ? min(nextHour, 23) : 9
        createEvent(from: context.date(on: day, hour: hour), to: nil, allDay: false)
    }

    /// Opens the editor for a new event at a given time. When `end` is nil, uses the default
    /// event duration from app settings.
    @discardableResult
    func createEvent(from start: Date, to end: Date?, allDay: Bool) -> Task<Void, Never> {
        closePopovers()
        selectedOccurrenceID = nil
        let (startMs, endMs) = (start.ms, end?.ms)
        return Task {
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

    /// Handles a click on an event: single-click selects and opens details (delayed to avoid
    /// flashing on double-click); double-click opens the editor.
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
        // Clicking the already-open event toggles it closed.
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

    /// Handles a click on a day's number or header; double-click opens the day view.
    func clickNumber(of day: Day, count: Int) {
        if count > 1 { openDay(day) } else { click(day: day, count: 1) }
    }

    func openDay(_ day: Day) {
        click(day: day, count: 1)
        setViewMode(.day)
    }

    /// Handles a click on empty space in the time grid; double-click creates an event starting at
    /// the snapped 15-minute slot.
    func click(_ point: GridPoint, count: Int) {
        click(day: point.day, count: 1)
        guard count > 1 else { return }
        let start = WallSpan.minutes(at: point.day, minute: TimeDrag.snappedDown(point.minute))
        let span = WallSpan(start: start, end: start + TimeDrag.step)
        createEvent(from: clock.context.instants(of: span).lowerBound, to: nil, allDay: false)
    }

    /// Opens the detail popover anchored to the selected event in the current view.
    func openSelectedEvent() {
        guard let occurrence = selectedOccurrence else { return }
        let context = clock.context
        let item = LayoutItem(occurrence, in: context)
        // Clamp to the first visible day for events that started earlier.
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

    /// If keyboard navigation opens an event hidden behind "+N more", open that day's overflow
    /// list first and anchor the detail popover there.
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

    /// Opens the editor for an existing editable event.
    func edit(_ occurrence: OccurrenceView) {
        guard occurrence.canEdit else { return }
        closePopovers()
        let (eventID, key) = (occurrence.eventId, occurrence.key)
        let isRecurring = occurrence.isRecurring
        Task { await openEditor(eventID: eventID, key: key, isRecurring: isRecurring) }
    }

    private func openEditor(eventID: String, key: String, isRecurring: Bool) async {
        let request = await perform(.openEvent) {
            // Google keeps a guest's edits local to their calendar without notifying other attendees.
            let isHeard = try $0.shiftNotice(eventId: eventID, key: key, scope: .allEvents) != nil
            return EditorRequest(
                draft: try $0.draftForEditing(eventId: eventID, key: key),
                existing: EventForm.Existing(
                    detail: try $0.eventDetail(eventId: eventID, key: key),
                    more: try $0.eventMore(eventId: eventID, key: key),
                    reachesOthers: isHeard),
                isRecurring: isRecurring)
        }
        if let request { editorRequest = request }
    }

    /// Closes the editor, prompting to discard if there are unsaved changes.
    func cancelEditing() {
        guard let form = editorForm, !form.isSaving else { return }
        if form.isChanged {
            asksToDiscard = true
        } else {
            Theme.Motion.run(Theme.Motion.leave) { editorRequest = nil }
        }
    }

    // MARK: Changing

    /// Prompts for confirmation, recurrence scope, and whether to email attendees, then deletes
    /// the event.
    func delete(_ occurrence: OccurrenceView) {
        guard occurrence.canEdit else { return }
        closePopovers()
        let (eventID, key) = (occurrence.eventId, occurrence.key)
        Task {
            let approval = await approval(for: .delete, of: occurrence, during: .deleteEvent) {
                try $0.deleteNotice(eventId: eventID, key: key, scope: $1)
            }
            guard let approval else { return }
            await perform(.deleteEvent) {
                try $0.deleteEvent(
                    eventId: eventID, key: key, scope: approval.scope,
                    notifyGuests: approval.notifiesGuests)
            }
        }
    }

    /// Creates a guest-free copy that can be edited without notifying attendees and opens it in
    /// the editor. Prompts whether to replace an invitation.
    @discardableResult
    func copyWithoutGuests(_ occurrence: OccurrenceView) -> Task<Void, Never>? {
        guard occurrence.canCopyWithoutGuests else { return nil }
        closePopovers()
        let (eventID, key) = (occurrence.eventId, occurrence.key)
        let title = occurrence.displayTitle
        return Task {
            guard
                let scope = await prompter.scope(
                    for: .copy, title: title, isRecurring: occurrence.isRecurring,
                    scopes: [.thisEvent, .allEvents]),
                let notice = await perform(
                    .copyEvent, { try $0.deleteNotice(eventId: eventID, key: key, scope: scope) })
            else { return }
            var replaces = false
            if let notice, notice.audience == .organizer {
                guard let answer = await prompter.replacesInvitation(title: title, notice: notice)
                else { return }
                replaces = answer
            }
            let copy = await perform(.copyEvent) { [replaces] in
                try $0.copyWithoutGuests(
                    eventId: eventID, key: key, scope: scope, replaces: replaces)
            }
            guard let copy else { return }
            await openEditor(
                eventID: copy.eventId, key: copy.key,
                isRecurring: occurrence.isRecurring && scope == .allEvents)
        }
    }

    /// Prompts for edit scope and attendee notification before applying a change. Returns nil
    /// when canceled or when determining the notification audience fails.
    private func approval(
        for change: EditPrompter.Change, of occurrence: OccurrenceView,
        during activity: EngineActivity,
        notice: @escaping @Sendable (EngineClient.Engine, EditScope) throws -> NoticeView?
    ) async -> EditPrompter.Approval? {
        do {
            return try await prompter.approval(
                for: change, title: occurrence.displayTitle, isRecurring: occurrence.isRecurring
            ) { scope in
                try await engine.run { try notice($0, scope) }
            }
        } catch {
            self.notice = UserNotice(error, during: activity)
            return nil
        }
    }

    /// Sends an RSVP reply. Recurring events prompt for this event or all events (Google Calendar
    /// does not support "this and following" RSVPs).
    func reply(_ reply: RsvpView, to occurrence: OccurrenceView) async {
        guard occurrence.canEdit else { return }
        // Close popovers so the scope dialog isn't obscured beneath them.
        if occurrence.isRecurring { closePopovers() }
        guard
            let scope = await prompter.scope(
                for: .reply, title: occurrence.displayTitle, isRecurring: occurrence.isRecurring,
                scopes: [.thisEvent, .allEvents])
        else { return }
        let (eventID, key) = (occurrence.eventId, occurrence.key)
        await perform(.reply) {
            try $0.replyToInvitation(
                eventId: eventID, key: key, scope: scope, reply: reply, comment: nil)
        }
    }

    /// Shifts an occurrence's start and end times, prompting for scope if recurring and for
    /// attendee email notification when applicable. Returns true if saved.
    @discardableResult
    func shift(
        _ occurrence: OccurrenceView, startBy startMinutes: Int, endBy endMinutes: Int
    ) async -> Bool {
        guard occurrence.canEdit, startMinutes != 0 || endMinutes != 0 else { return false }
        let (eventID, key) = (occurrence.eventId, occurrence.key)
        let approval = await approval(for: .move, of: occurrence, during: .saveEvent) {
            try $0.shiftNotice(eventId: eventID, key: key, scope: $1)
        }
        guard let approval else { return false }
        return await perform(.saveEvent) {
            try $0.shiftOccurrence(
                eventId: eventID, key: key, startDeltaMinutes: Int64(startMinutes),
                endDeltaMinutes: Int64(endMinutes), scope: approval.scope,
                notifyGuests: approval.notifiesGuests)
        } != nil
    }
}
