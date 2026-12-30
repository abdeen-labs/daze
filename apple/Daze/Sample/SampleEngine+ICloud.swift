#if DEBUG
    import DazeFFI

    /// The sample data has no system calendars, so running on it never reaches the real ones.
    nonisolated extension SampleEngine {
        func setSystemCalendars(store: any SystemCalendarStore) throws {}
        func systemCalendarsChanged() throws {}
        func createIcloudCalendar(name: String, color: String) throws -> CalendarView {
            throw DazeError.ReadOnly(message: "sample data has no iCloud account")
        }
    }
#endif
