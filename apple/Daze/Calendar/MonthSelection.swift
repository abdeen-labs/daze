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
}
