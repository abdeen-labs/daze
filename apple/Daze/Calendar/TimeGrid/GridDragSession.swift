import DazeFFI
import Foundation

/// The drag in progress in the day or week view. Gestures only report positions here;
/// `TimeDrag` and `DayDrag` work out what they mean.
///
/// After the pointer lets go, the preview stays until the engine's answer arrives, so the
/// event doesn't flick back to where it was. When the person cancels, or the change fails,
/// the preview goes away and the event is where it always was.
@Observable
final class GridDragSession {
    enum Drag: Equatable {
        case time(TimeDrag)
        case day(DayDrag)
    }

    private(set) var drag: Drag?
    /// The event being dragged, or nil while creating one. Kept apart from `drag` so the
    /// blocks underneath don't redraw as the pointer moves.
    private(set) var occurrence: OccurrenceView?

    /// Kept up to date by the view.
    @ObservationIgnored var geometry = TimeGridGeometry(
        days: Day(number: 0)..<Day(number: 1), width: 1, hourHeight: Theme.Grid.hourHeight)

    private enum Stage {
        /// `idle` also covers the rest of a drag that was cancelled.
        case idle, dragging
        /// Waiting for the person's answer or the engine's.
        case saving
        /// Saved; the preview goes away with the next reload.
        case saved
    }
    @ObservationIgnored private var stage = Stage.idle
    /// Where the pointer went down. It stays put when the grid scrolls during a drag. Nil
    /// between gestures.
    @ObservationIgnored private var origin: GridPoint?
    @ObservationIgnored private(set) var gestureCount = 0

    var timeDrag: TimeDrag? {
        if case .time(let drag) = drag { drag } else { nil }
    }

    var dayDrag: DayDrag? {
        if case .day(let drag) = drag { drag } else { nil }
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

    /// The pointer let go. Returns the save, for tests to wait on.
    @discardableResult
    func end(in model: AppModel) -> Task<Void, Never>? {
        origin = nil
        guard stage == .dragging, let drag else { return nil }
        switch drag {
        case .time(let time) where occurrence == nil:
            let instants = model.clock.context.instants(of: time.span)
            clear()
            model.createEvent(from: instants.lowerBound, to: instants.upperBound, allDay: false)
            return nil
        case .time(let time):
            return save(time.change, in: model)
        case .day(let day) where occurrence == nil:
            let context = model.clock.context
            clear()
            model.createEvent(
                from: context.start(of: day.days.lowerBound),
                to: context.start(of: day.days.upperBound + 1), allDay: true)
            return nil
        case .day(let day):
            return save(day.change, in: model)
        }
    }

    /// A gesture stopped, perhaps without reporting its end, as when the system takes the
    /// pointer away.
    func gestureStopped(_ gesture: Int) {
        guard gesture == gestureCount, origin != nil else { return }
        origin = nil
        if stage == .dragging { clear() }
    }

    // MARK: From the view

    /// Escape was pressed, or the grid turned to other days. The pointer is then ignored
    /// until it lets go. Returns whether there was a drag to cancel.
    @discardableResult
    func cancel() -> Bool {
        guard stage == .dragging else { return false }
        clear()
        return true
    }

    /// New occurrences arrived.
    func reloaded() {
        if stage == .saved { clear() }
    }

    // MARK: Steps

    /// Starts a drag or continues it. Returns where it began, or nil when it doesn't count.
    private func begin(
        _ occurrence: OccurrenceView?, at start: CGPoint, in model: AppModel
    ) -> GridPoint? {
        if let origin { return stage == .dragging ? origin : nil }
        gestureCount += 1
        let origin = geometry.point(at: start)
        self.origin = origin
        guard stage != .saving, occurrence?.canEdit ?? true else { return nil }
        stage = .dragging
        self.occurrence = occurrence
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
        if next != drag { drag = next }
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
                clear()
                return
            }
            stage = .saved
            // In case the reload never comes, such as when it fails.
            try? await Task.sleep(for: .seconds(1))
            reloaded()
        }
    }

    private func clear() {
        drag = nil
        occurrence = nil
        stage = .idle
    }
}
