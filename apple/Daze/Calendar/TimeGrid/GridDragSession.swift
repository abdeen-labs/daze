import DazeFFI
import Foundation

/// The drag in progress in the day or week view. Gestures only report positions here;
/// `TimeDrag` and `DayDrag` work out what they mean.
///
/// After the pointer is released, the preview stays until the engine responds so the event
/// doesn't flicker back. If the user cancels or the save fails, the preview clears and the
/// event returns to its original position.
@Observable
final class GridDragSession {
    enum Drag: Equatable {
        case time(TimeDrag)
        case day(DayDrag)
        case reminder(ReminderDrag)
    }

    private(set) var drag: Drag?
    /// The event being dragged, or nil while creating one. Kept apart from `drag` so the
    /// blocks underneath don't redraw as the pointer moves.
    private(set) var occurrence: OccurrenceView?
    /// Reminder currently being dragged.
    private(set) var reminder: ReminderEntry?

    /// Kept up to date by the view.
    @ObservationIgnored var geometry = TimeGridGeometry(
        days: Day(number: 0)..<Day(number: 1), width: 1, hourHeight: Theme.Grid.hourHeight)
    /// Current scroll offset and all-day header height for converting reminder drags across the
    /// time grid and all-day boundary.
    @ObservationIgnored var scrolled: CGFloat = 0
    @ObservationIgnored var allDayHeight: CGFloat = 0

    private enum Stage {
        /// `idle` also covers the remainder of a canceled drag.
        case idle, dragging
        /// Waiting for scope confirmation or the engine response.
        case saving
        /// Saved; the preview clears on the next reload.
        case saved
    }
    @ObservationIgnored private var stage = Stage.idle
    /// Where the pointer went down. It stays put when the grid scrolls during a drag. Nil
    /// between gestures.
    @ObservationIgnored private var origin: GridPoint?
    @ObservationIgnored private(set) var gestureCount = 0

    /// Whether an event or reminder is being dragged, or its preview is still on screen.
    var isActive: Bool { occurrence != nil || reminder != nil }

    var timeDrag: TimeDrag? {
        if case .time(let drag) = drag { drag } else { nil }
    }

    var dayDrag: DayDrag? {
        if case .day(let drag) = drag { drag } else { nil }
    }

    var reminderDrag: ReminderDrag? {
        if case .reminder(let drag) = drag { drag } else { nil }
    }

    // MARK: From the gestures

    /// `occurrence` is nil when creating.
    func update(
        _ kind: TimeDrag.Kind, _ occurrence: OccurrenceView?, from start: CGPoint,
        to location: CGPoint, in model: AppModel
    ) {
        guard let origin = begin(occurrence, at: start, in: model) else { return }
        show(.time(TimeDrag(kind: kind, from: origin, to: geometry.point(at: location))))
    }

    /// The same in the all-day section, by whole days.
    func updateDays(
        _ occurrence: OccurrenceView?, from start: CGPoint, to location: CGPoint, in model: AppModel
    ) {
        guard let origin = begin(occurrence, at: start, in: model) else { return }
        let kind = occurrence.map { DayDrag.Kind.move($0.days(in: model.clock.context)) }
        show(
            .day(
                DayDrag(
                    kind: kind ?? .create, from: origin.day, to: geometry.day(atX: location.x))))
    }

    /// Updates an active reminder drag from either the time grid (`isInGrid == true`) or the
    /// all-day section.
    func update(
        _ entry: ReminderEntry, isInGrid: Bool, from start: CGPoint, to location: CGPoint,
        in model: AppModel
    ) {
        guard let due = entry.reminder.due else { return }
        let isFirst = origin == nil
        guard let origin = begin(nil, reminder: entry, at: start, in: model) else { return }
        if isFirst { model.select(entry) }
        show(
            .reminder(
                ReminderDrag(
                    due: due, from: isInGrid ? .time(origin) : .day(entry.day),
                    to: place(of: location, isInGrid: isInGrid))))
    }

    /// Maps a drag location to an all-day slot or timed grid point using the vertical boundary
    /// between sections.
    private func place(of location: CGPoint, isInGrid: Bool) -> ReminderDrag.Place {
        if isInGrid {
            return location.y < scrolled
                ? .day(geometry.day(atX: location.x)) : .time(geometry.point(at: location))
        }
        guard location.y > allDayHeight else { return .day(geometry.day(atX: location.x)) }
        return .time(
            geometry.point(at: CGPoint(x: location.x, y: location.y - allDayHeight + scrolled)))
    }

    /// The pointer let go. Returns the save, or the opening of the editor, for tests to wait on.
    @discardableResult
    func end(in model: AppModel) -> Task<Void, Never>? {
        origin = nil
        guard stage == .dragging, let drag else { return nil }
        switch drag {
        case .time(let time) where occurrence == nil:
            let instants = model.clock.context.instants(of: time.span)
            return open(
                model.createEvent(
                    from: instants.lowerBound, to: instants.upperBound, allDay: false))
        case .time(let time):
            return save(time.change, in: model)
        case .day(let day) where occurrence == nil:
            let context = model.clock.context
            return open(
                model.createEvent(
                    from: context.start(of: day.days.lowerBound),
                    to: context.start(of: day.days.upperBound + 1), allDay: true))
        case .day(let day):
            return save(day.change, in: model)
        case .reminder(let drag):
            return save(drag.target, in: model)
        }
    }

    /// A gesture stopped, perhaps without reporting its end, as when the system takes the
    /// pointer away.
    func gestureStopped(_ gesture: Int) {
        guard gesture == gestureCount, origin != nil else { return }
        origin = nil
        if stage == .dragging { abandon() }
    }

    // MARK: From the view

    /// Escape was pressed, or the grid turned to other days. The pointer is then ignored
    /// until it lets go. Returns whether there was a drag to cancel.
    @discardableResult
    func cancel() -> Bool {
        guard stage == .dragging else { return false }
        abandon()
        return true
    }

    /// New occurrences arrived.
    func reloaded() {
        if stage == .saved { clear() }
    }

    // MARK: Steps

    /// Starts a drag or continues it. Returns where it began, or nil when it doesn't count.
    private func begin(
        _ occurrence: OccurrenceView?, reminder: ReminderEntry? = nil, at start: CGPoint,
        in model: AppModel
    ) -> GridPoint? {
        if let origin { return stage == .dragging ? origin : nil }
        gestureCount += 1
        let origin = geometry.point(at: start)
        self.origin = origin
        guard stage != .saving, occurrence?.canEdit ?? true, reminder?.reminder.canEdit ?? true
        else { return nil }
        stage = .dragging
        self.occurrence = occurrence
        self.reminder = reminder
        model.closePopovers()
        if let occurrence {
            model.select(occurrence, on: origin.day)
        } else {
            model.selectedOccurrenceID = nil
            model.selectedDay = origin.day
        }
        return origin
    }

    private func show(_ next: Drag) {
        // The pointer moves many times within one quarter hour.
        guard next != drag else { return }
        if drag == nil {
            drag = next
        } else {
            Theme.Motion.run(Theme.Motion.snap) { drag = next }
        }
    }

    /// Keeps the new event's preview until the editor shows its own.
    private func open(_ editor: Task<Void, Never>) -> Task<Void, Never> {
        stage = .saving
        return Task {
            await editor.value
            clear()
        }
    }

    private func save(_ change: (start: Int, end: Int)?, in model: AppModel) -> Task<Void, Never>? {
        guard let occurrence, let change else {
            clear()
            return nil
        }
        stage = .saving
        return Task {
            guard await model.shift(occurrence, startBy: change.start, endBy: change.end),
                // The reload may already have come and gone.
                model.occurrences.contains(occurrence)
            else {
                abandon()
                return
            }
            stage = .saved
            // In case the reload never comes, such as when it fails.
            try? await Task.sleep(for: .seconds(1))
            reloaded()
        }
    }

    private func save(_ due: ReminderDueView?, in model: AppModel) -> Task<Void, Never>? {
        guard let reminder = reminder?.reminder, let due else {
            clear()
            return nil
        }
        stage = .saving
        return Task {
            guard await model.reminders.reschedule(reminder, to: due),
                model.reminders.isLoaded(reminder)
            else {
                abandon()
                return
            }
            stage = .saved
            try? await Task.sleep(for: .seconds(1))
            reloaded()
        }
    }

    /// Fades the preview out over the event, which hasn't moved.
    private func abandon() {
        Theme.Motion.run(Theme.Motion.leave) { clear() }
    }

    private func clear() {
        drag = nil
        occurrence = nil
        reminder = nil
        stage = .idle
    }
}
