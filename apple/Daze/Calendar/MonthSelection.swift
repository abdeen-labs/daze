import DazeFFI

/// Moving the selection with the keyboard.
extension AppModel {
    /// Moves the selected day, scrolling minimally in month view or navigating to the containing
    /// period in day and week views.
    func moveSelectedDay(by days: Int) {
        guard let selectedDay else {
            closePopovers()
            self.selectedDay =
                visibleDays.contains(clock.today)
                ? clock.today : max(periodDays.lowerBound, visibleDays.lowerBound)
            return
        }
        let day = selectedDay + days
        guard viewMode == .month || visibleDays.contains(day) else { return go(to: day) }
        closePopovers()
        selectedOccurrenceID = nil
        self.selectedDay = day
        scrollMonth(
            to: MonthScroll.top(revealing: day, from: visibleDays.lowerBound, in: clock.context))
    }
}
