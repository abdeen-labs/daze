import DazeFFI
import Foundation

/// Coordinates active drag gestures in the day and week views. Gestures report raw coordinates;
/// `TimeDrag` and `DayDrag` compute the resulting time or day changes.
///
/// After pointer release, the preview remains visible until the engine reloads so the event does
/// not flicker back. On cancellation or save failure, the preview clears and the event returns to
/// its original position.
@Observable
final class GridDragSession {
    enum Drag: Equatable {
        case time(TimeDrag)
        case day(DayDrag)
        case reminder(ReminderDrag)
    }

    private(set) var drag: Drag?
    /// Event currently being dragged, or nil while drag-creating. Stored separately from `drag`
    /// so underlying event blocks do not redraw on every pointer move.
    private(set) var occurrence: OccurrenceView?
    /// Reminder currently being dragged.
    private(set) var reminder: ReminderEntry?

    /// Updated by the host view whenever grid dimensions or visible days change.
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
    /// Initial drag-start grid point, preserved across grid scrolling during a drag; nil when idle.
    @ObservationIgnored private var origin: GridPoint?
    @ObservationIgnored private(set) var gestureCount = 0

    /// True while an event or reminder drag is active or its post-drop preview is still displayed.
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

    // MARK: Gesture input

    /// Updates a timed drag; `occurrence` is nil when drag-creating a new event.
    func update(
        _ kind: TimeDrag.Kind, _ occurrence: OccurrenceView?, from start: CGPoint,
        to location: CGPoint, in model: AppModel
    ) {
        guard let origin = begin(occurrence, at: start, in: model) else { return }
        show(.time(TimeDrag(kind: kind, from: origin, to: geometry.point(at: location))))
    }

    /// Updates an all-day drag in whole-day increments; `occurrence` is nil when drag-creating.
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

    /// Commits the drag on pointer release. Returns the save or editor-presentation task for tests
    /// to await.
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

    /// Cancels an interrupted gesture that ended without firing `.onEnded` (e.g., system interruption).
    func gestureStopped(_ gesture: Int) {
        guard gesture == gestureCount, origin != nil else { return }
        origin = nil
        if stage == .dragging { abandon() }
    }

    // MARK: View lifecycle

    /// Cancels the active drag (e.g., on Escape or page navigation), ignoring further pointer
    /// events until release. Returns true if a drag was active.
    @discardableResult
    func cancel() -> Bool {
        guard stage == .dragging else { return false }
        abandon()
        return true
    }

    /// Clears the post-save preview once reloaded occurrences arrive.
    func reloaded() {
        if stage == .saved { clear() }
    }

    // MARK: Steps

    /// Starts or continues a drag session, returning the origin point or nil if the gesture is
    /// ineligible (e.g., read-only item or save in progress).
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
        // Skip redundant updates while the pointer remains within the same 15-minute snap increment.
        guard next != drag else { return }
        if drag == nil {
            drag = next
        } else {
            Theme.Motion.run(Theme.Motion.snap) { drag = next }
        }
    }

    /// Retains the creation preview until the editor opens and renders its own preview.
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
                // Skip waiting if the reload already completed before `shift` returned.
                model.occurrences.contains(occurrence)
            else {
                abandon()
                return
            }
            stage = .saved
            // Fallback timeout in case the reload fails or never arrives.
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

    /// Fades out the drag preview while leaving the original event in place.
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
