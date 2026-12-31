import DazeFFI
import Foundation

/// Reminder selection, presentation, and editing actions on `AppModel`.
extension AppModel {
    /// Reminder entries visible within `loadedDays`.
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

    /// Handles clicks on a reminder: single click toggles the detail card; double click opens the editor.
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

    /// Opens the detail card for the selected reminder at its anchor in the current view.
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

    /// Opens the day's overflow list if the active reminder detail is hidden behind "+N more".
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

    /// Navigates to and opens a reminder selected from outside the grid (e.g., search).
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
        // Canceled if the user clicks elsewhere or navigates to other days.
        pendingClick = Task {
            await reminders.reload(loadedDays)
            guard !Task.isCancelled, reminders.isLoaded(reminder) else { return }
            select(entry)
            openSelectedReminder()
        }
    }

    // MARK: Changing

    /// Opens the editor for a new reminder, defaulting to the selected or focused day.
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

    /// Prompts for confirmation before deleting a reminder.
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

    /// Moves selection to the next or previous visible event or reminder. Returns false at the
    /// boundary so keyboard focus can advance to the next control.
    func selectNextOccurrence(backward: Bool) -> Bool {
        let context = clock.context
        // Month view preloads weeks beyond `visibleDays`.
        var items = occurrences.filter { $0.days(in: context).overlaps(visibleDays) }
            .map { (item: Item.event($0), place: LayoutItem($0, in: context)) }
        let entries = reminderEntries.filter { visibleDays.contains($0.day) }
        if !entries.isEmpty {
            items += entries.map { (.reminder($0), LayoutItem($0, in: context)) }
            // Events are already sorted; stable-sort keeps events ahead of reminders at the same timestamp.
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
