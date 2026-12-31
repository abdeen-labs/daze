import DazeFFI
import EventKit

// Conversions between EventKit reminder types and engine FFI records.

nonisolated extension SystemReminderList {
    init(_ list: any StoreReminderList) {
        self.init(
            id: list.id, title: list.name, color: list.hex, accountId: list.accountID,
            account: list.accountName, allowsChanges: list.allowsChanges)
    }
}

nonisolated extension SystemReminder {
    /// Returns nil if the reminder was deleted while being read.
    init?(_ reminder: any StoreReminder) {
        guard let list = reminder.home else { return nil }
        self.init(
            id: reminder.localID, listId: list.id, title: reminder.name, notes: reminder.text,
            url: reminder.link?.absoluteString,
            due: reminder.dueDateComponents.flatMap { SystemDue($0) },
            priority: Int32(clamping: reminder.priority), isCompleted: reminder.isCompleted,
            completedMs: reminder.completionDate?.ms, rules: reminder.rules.map { SystemRule($0) },
            alarmsMs: (reminder.alarms ?? []).compactMap { $0.plainDate?.ms })
    }
}

nonisolated extension SystemDue {
    /// Returns nil if year, month, or day is missing.
    init?(_ components: DateComponents) {
        guard let year = components.year, let month = components.month, let day = components.day
        else { return nil }
        let time = components.hour.map { hour in
            SystemDueTime(
                hour: Int32(clamping: hour), minute: Int32(clamping: components.minute ?? 0),
                second: Int32(clamping: components.second ?? 0))
        }
        self.init(
            year: Int32(clamping: year), month: Int32(clamping: month), day: Int32(clamping: day),
            time: time, timeZone: time == nil ? nil : components.timeZone?.identifier)
    }
}

nonisolated extension DateComponents {
    init(_ due: SystemDue) throws {
        let zone = try due.timeZone.map { name in
            guard let zone = TimeZone(identifier: name) else {
                throw SystemCalendarError.Refused(message: "unknown time zone")
            }
            return zone
        }
        // EventKit requires a Gregorian calendar and throws an ObjC exception otherwise.
        self.init(
            calendar: Calendar(identifier: .gregorian), timeZone: due.time == nil ? nil : zone,
            year: Int(due.year), month: Int(due.month), day: Int(due.day),
            hour: due.time.map { Int($0.hour) }, minute: due.time.map { Int($0.minute) },
            second: due.time.map { Int($0.second) })
    }
}

nonisolated extension EKAlarm {
    /// Absolute trigger date for time-based alarms; nil for location-based or relative alarms.
    var plainDate: Date? { structuredLocation == nil ? absoluteDate : nil }
}
