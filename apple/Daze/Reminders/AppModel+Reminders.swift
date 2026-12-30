import DazeFFI
import Foundation

/// Selecting, opening, and changing reminders in the calendar.
extension AppModel {
    /// What shows in the loaded days.
    var reminderEntries: [ReminderEntry] {
        reminders.entries(in: loadedDays, today: clock.today)
    }

    var selectedReminder: ReminderEntry? {
        reminders.selectedID.flatMap { reminders.entry(id: $0, today: clock.today) }
    }

    func select(_ entry: ReminderEntry) {
        selectedOccurrenceID = nil
        reminders.selectedID = entry.id
        selectedDay = entry.day
    }

    /// A click on a reminder's title. It works as for events: one click opens the card, two
    /// open the editor.
    func click(_ entry: ReminderEntry, count: Int, anchor: DetailPresentation.Anchor) {
        pendingClick?.cancel()
        select(entry)
        if count > 1, entry.reminder.canEdit {
            edit(entry.reminder)
            return
        }
        if reminders.openDetail == ReminderModel.Detail(entryID: entry.id, anchor: anchor) {
            reminders.openDetail = nil
            return
        }
        pendingClick = Task {
            try? await Task.sleep(for: .milliseconds(180))
            guard !Task.isCancelled else { return }
            open(entry, at: anchor)
        }
    }

    func open(_ entry: ReminderEntry, at anchor: DetailPresentation.Anchor) {
        select(entry)
        openDetail = nil
        reminders.openDetail = ReminderModel.Detail(entryID: entry.id, anchor: anchor)
    }

    /// Opens the card of the selected reminder where the current view shows it.
    func openSelectedReminder() {
        guard let entry = selectedReminder else { return }
        let anchor: DetailPresentation.Anchor =
            if viewMode == .month {
                .chip(week: clock.context.startOfWeek(containing: entry.day))
            } else if entry.minute == nil {
                .chip(week: visibleDays.lowerBound)
            } else {
                .block(day: entry.day)
            }
        open(entry, at: anchor)
    }

    /// As `openInListIfHidden(in:showing:)` does for events.
    func openReminderInListIfHidden(in row: WeekLayout, showing fitted: WeekLayout.Fitted) {
        guard let detail = reminders.openDetail, detail.anchor == .chip(week: row.start),
            !fitted.segments.contains(where: { $0.id == detail.entryID }),
            let segment = row.segments.first(where: { $0.id == detail.entryID })
        else { return }
        let day = row.start + segment.columns.lowerBound
        reminders.openDetail = nil
        openDayList = day
        pendingClick = Task {
            try? await Task.sleep(for: .milliseconds(350))
            guard !Task.isCancelled, openDayList == day else { return }
            reminders.openDetail = ReminderModel.Detail(
                entryID: detail.entryID, anchor: .list(day: day))
        }
    }

    /// Shows a reminder that was found elsewhere, such as by the search.
    func show(_ reminder: ReminderView) {
        guard let day = reminder.due?.day else {
            closePopovers()
            showsAgenda = true
            reminders.showsUndated = true
            open(ReminderEntry(reminder, on: clock.today), at: .agenda)
            return
        }
        go(to: day)
        let entry = ReminderEntry(reminder, on: day)
        // Canceled by a click, or by turning to other days.
        pendingClick = Task {
            await reminders.reload(loadedDays)
            guard !Task.isCancelled, reminders.isLoaded(reminder) else { return }
            select(entry)
            openSelectedReminder()
        }
    }

    // MARK: Changing

    /// Opens the editor for a new reminder, on the selected day unless told otherwise.
    func createReminder(on day: Day? = nil) {
        let day = day ?? selectedDay ?? (visibleDays.contains(clock.today) ? clock.today : focusedDay)
        closePopovers()
        selectedOccurrenceID = nil
        Task { await reminders.create(due: ReminderDueView(day: day, minute: nil), at: clock) }
    }

    func edit(_ reminder: ReminderView) {
        guard reminder.canEdit else { return }
        closePopovers()
        Task { await reminders.edit(reminder, at: clock) }
    }

    /// Asks first, because there is no way back.
    func delete(_ reminder: ReminderView) {
        guard reminder.canEdit else { return }
        closePopovers()
        reminders.toDelete = reminder
    }

    // MARK: Stepping through the calendar

    private enum Item {
        case event(OccurrenceView)
        case reminder(ReminderEntry)
    }

    /// Selects the next event or reminder on screen, starting from the selected day. Returns
    /// false at the end, so the focus can move on to the next control.
    func selectNextOccurrence(backward: Bool) -> Bool {
        let context = clock.context
        // The month has more loaded than it shows.
        var items = occurrences.filter { $0.days(in: context).overlaps(visibleDays) }
            .map { (item: Item.event($0), place: LayoutItem($0, in: context)) }
        let entries = reminderEntries.filter { visibleDays.contains($0.day) }
        if !entries.isEmpty {
            items += entries.map { (.reminder($0), LayoutItem($0, in: context)) }
            // Events are in order already, and stay before a reminder at the same time.
            items = items.enumerated().sorted {
                ($0.element.place.startMs, $0.offset) < ($1.element.place.startMs, $1.offset)
            }.map(\.element)
        }
        let selected = selectedOccurrenceID ?? reminders.selectedID
        let next: Int?
        if let selected, let index = items.firstIndex(where: { $0.place.id == selected }) {
            next = index + (backward ? -1 : 1)
        } else if let day = selectedDay {
            next =
                backward
                ? items.lastIndex { $0.place.days.lowerBound <= day }
                : items.firstIndex { $0.place.days.lowerBound >= day }
        } else {
            next = backward ? items.indices.last : items.indices.first
        }
        guard let next, items.indices.contains(next) else { return false }
        closePopovers()
        switch items[next].item {
        case .event(let event):
            select(event, on: max(items[next].place.days.lowerBound, visibleDays.lowerBound))
        case .reminder(let entry): select(entry)
        }
        return true
    }
}
