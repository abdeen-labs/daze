import DazeFFI

/// Moving the selection with the keyboard.
extension AppModel {
    /// Moves the selected day. Leaving the period turns to the one the day is in.
    func moveSelectedDay(by days: Int) {
        guard let selectedDay else {
            go(to: periodDays.contains(clock.today) ? clock.today : periodDays.lowerBound)
            return
        }
        let day = selectedDay + days
        if periodDays.contains(day) {
            closePopovers()
            selectedOccurrenceID = nil
            self.selectedDay = day
        } else {
            go(to: day)
        }
    }

    /// Selects the next event on screen, starting from the selected day. Returns false at
    /// the end, so the focus can move on to the next control.
    func selectNextOccurrence(backward: Bool) -> Bool {
        let context = clock.context
        let next: OccurrenceView?
        if let id = selectedOccurrenceID, let index = occurrences.firstIndex(where: { $0.id == id }) {
            let target = index + (backward ? -1 : 1)
            next = occurrences.indices.contains(target) ? occurrences[target] : nil
        } else if let day = selectedDay {
            next =
                backward
                ? occurrences.last { $0.days(in: context).lowerBound <= day }
                : occurrences.first { $0.days(in: context).lowerBound >= day }
        } else {
            next = backward ? occurrences.last : occurrences.first
        }
        guard let next else { return false }
        closePopovers()
        select(next, on: max(next.days(in: context).lowerBound, visibleDays.lowerBound))
        return true
    }
}
