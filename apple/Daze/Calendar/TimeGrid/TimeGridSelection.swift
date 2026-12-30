import DazeFFI

nonisolated enum ArrowDirection: Sendable {
    case left, right, up, down
}

/// Moving the selection in the day and week views.
extension AppModel {
    /// Up and down step through events in time, from day to day. Left and right change the
    /// day and, when an event is selected, pick the one nearest in time there.
    func moveSelectionInTimeGrid(_ direction: ArrowDirection) {
        switch direction {
        case .up, .down:
            if selectedDay == nil, selectedOccurrenceID == nil {
                selectedDay =
                    visibleDays.contains(clock.today) ? clock.today : visibleDays.lowerBound
            }
            _ = selectNextOccurrence(backward: direction == .up)
        case .left, .right:
            let selected = selectedOccurrence
            let period = visibleDays
            moveSelectedDay(by: direction == .left ? -1 : 1)
            // The events of another period are still loading.
            guard let selected, let day = selectedDay, visibleDays == period else { return }
            if let near = Self.nearest(to: selected, on: day, among: occurrences, in: clock.context) {
                select(near, on: day)
            }
        }
    }

    /// The event on `day` of the same kind (in the grid or in the all-day section) that
    /// starts closest to the time of day `occurrence` does. The earlier one wins a tie.
    nonisolated static func nearest(
        to occurrence: OccurrenceView, on day: Day, among all: [OccurrenceView],
        in context: DateContext
    ) -> OccurrenceView? {
        func minute(_ other: OccurrenceView) -> Int {
            let span = other.wallSpan(in: context)
            return span.start - WallSpan.minutes(at: span.startDay, minute: 0)
        }
        let isBar = LayoutItem(occurrence, in: context).isBar
        let target = minute(occurrence)
        return
            all
            .filter {
                let item = LayoutItem($0, in: context)
                return item.isBar == isBar && item.days.contains(day)
            }
            .min { abs(minute($0) - target) < abs(minute($1) - target) }
    }
}
