import DazeFFI
import Foundation

/// A date and time as a clock on the wall shows it, to the minute and with no zone.
///
/// It is a plain count of minutes, so moving a start and its end by the same amount keeps
/// their distance on the clock whatever daylight saving does. The engine turns wall times
/// into instants; nothing in the form does.
nonisolated struct WallTime: Hashable, Comparable, Sendable {
    /// Minutes since midnight on January 1, 1970, on the same wall clock.
    var minutes: Int

    init(minutes: Int) {
        self.minutes = minutes
    }

    init(day: Day, minuteOfDay: Int) {
        minutes = day.number * 1440 + minuteOfDay
    }

    init(_ time: LocalDateTime) {
        self.init(
            day: Day(LocalDate(year: time.year, month: time.month, day: time.day)),
            minuteOfDay: Int(time.hour * 60 + time.minute))
    }

    var day: Day { Day(number: (minutes - minuteOfDay) / 1440) }

    var minuteOfDay: Int {
        let rest = minutes % 1440
        return rest < 0 ? rest + 1440 : rest
    }

    var localDateTime: LocalDateTime {
        let date = day.localDate
        return LocalDateTime(
            year: date.year, month: date.month, day: date.day, hour: Int32(minuteOfDay / 60),
            minute: Int32(minuteOfDay % 60))
    }

    /// The instant at which a clock in GMT shows this time. Date pickers and formatters that
    /// are set to GMT show every wall time, including ones a zone skips.
    var gmtDate: Date {
        get { Date(timeIntervalSince1970: Double(minutes) * 60) }
        set { minutes = Int((newValue.timeIntervalSince1970 / 60).rounded(.down)) }
    }

    static func < (a: WallTime, b: WallTime) -> Bool { a.minutes < b.minutes }
    static func + (time: WallTime, minutes: Int) -> WallTime {
        WallTime(minutes: time.minutes + minutes)
    }
    static func - (a: WallTime, b: WallTime) -> Int { a.minutes - b.minutes }
}

nonisolated extension Day {
    /// Midnight in GMT, for date pickers that are set to GMT.
    var gmtDate: Date {
        get { WallTime(day: self, minuteOfDay: 0).gmtDate }
        set {
            var time = WallTime(minutes: 0)
            time.gmtDate = newValue
            self = time.day
        }
    }
}

nonisolated extension DateContext {
    /// The same locale and week in GMT, for showing wall times.
    var wallClock: DateContext { inZone(.gmt) }

    func inZone(_ zone: TimeZone) -> DateContext {
        DateContext(
            timeZone: zone, locale: calendar.locale ?? .current,
            firstWeekday: calendar.firstWeekday)
    }

    /// A time of day such as "9:00 AM", from minutes after midnight.
    func timeOfDay(minute: Int) -> String {
        WallTime(minutes: minute).gmtDate.formatted(wallClock.style.hour().minute())
    }
}
