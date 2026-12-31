import DazeFFI
import Foundation

/// A calendar placement for a reminder. Overdue reminders have two entries: their due date and today.
nonisolated struct ReminderEntry: Equatable, Identifiable, Sendable {
    let reminder: ReminderView
    let day: Day
    /// True when shown on today's date as a carried-over overdue reminder.
    let isCarried: Bool

    var id: String { "reminder/\(reminder.id)/\(reminder.key)/\(isCarried ? "today" : "due")" }

    /// Minutes after midnight for timed placement, or nil for the all-day section.
    var minute: Int? { isCarried ? nil : reminder.due?.minute }

    init(_ reminder: ReminderView, on day: Day, isCarried: Bool = false) {
        self.reminder = reminder
        self.day = day
        self.isCarried = isCarried
    }

    /// Creates an entry on the reminder's due date, or returns nil if undated.
    init?(due reminder: ReminderView) {
        guard let day = reminder.due?.day else { return nil }
        self.init(reminder, on: day)
    }

    /// Builds entries visible in `days`, including overdue reminders carried over onto `today`.
    static func entries(
        due: [ReminderView], overdue: [ReminderView], in days: Range<Day>, today: Day
    ) -> [ReminderEntry] {
        let carried =
            days.contains(today) ? overdue.map { ReminderEntry($0, on: today, isCarried: true) } : []
        return carried + due.compactMap(ReminderEntry.init(due:)).filter { days.contains($0.day) }
    }
}

nonisolated extension ReminderDueView {
    var day: Day {
        switch self {
        case .date(let date): Day(date)
        case .at(let time): WallTime(time).day
        }
    }

    /// Minutes after midnight, or nil for date-only reminders.
    var minute: Int? {
        switch self {
        case .date: nil
        case .at(let time): WallTime(time).minuteOfDay
        }
    }

    init(day: Day, minute: Int?) {
        self =
            if let minute {
                .at(time: WallTime(day: day, minuteOfDay: minute).localDateTime)
            } else {
                .date(date: day.localDate)
            }
    }
}

nonisolated extension ReminderView {
    var displayTitle: String {
        title.isEmpty
            ? String(localized: "Untitled", comment: "Shown for a reminder that has no title.")
            : title
    }

    /// Returns true if incomplete and past its overdue threshold (end of due day for date-only reminders).
    func isOverdue(nowMs: Int64) -> Bool {
        !isCompleted && overdueMs.map { $0 <= nowMs } ?? false
    }

    /// Formatted due date, e.g., "Today", "Yesterday, 9:00 AM", or "Mon, Jan 11, 9:00 AM".
    func dueWording(today: Day, in context: DateContext) -> String? {
        guard let due else { return nil }
        let date =
            switch today.distance(to: due.day) {
            case 0: String(localized: "Today")
            case 1: String(localized: "Tomorrow")
            case -1: String(localized: "Yesterday")
            default:
                context.format(
                    due.day,
                    due.day.components.year == today.components.year
                        ? context.style.weekday(.abbreviated).month(.abbreviated).day()
                        : context.style.month(.abbreviated).day().year())
            }
        guard let minute = due.minute else { return date }
        return String(
            localized: "\(date), \(context.timeOfDay(minute: minute))",
            comment: "Reminder date followed by time.")
    }

    /// VoiceOver value: due date, state, priority, and list.
    func accessibilityDescription(
        listName: String?, today: Day, nowMs: Int64, in context: DateContext
    ) -> String {
        var parts: [String] = []
        if isOverdue(nowMs: nowMs) { parts.append(String(localized: "Overdue")) }
        if let due = dueWording(today: today, in: context) {
            parts.append(String(localized: "Due \(due)", comment: "Due date of a reminder."))
        }
        if priority != .none { parts.append(priority.sentence) }
        if repeats { parts.append(String(localized: "Repeats")) }
        if let listName {
            parts.append(
                String(localized: "\(listName) list", comment: "Which list a reminder is in, read by VoiceOver."))
        }
        return parts.joined(separator: ", ")
    }
}

nonisolated extension ReminderPriorityView {
    var label: String {
        switch self {
        case .none: String(localized: "None", comment: "Priority of a reminder.")
        case .low: String(localized: "Low", comment: "Priority of a reminder.")
        case .medium: String(localized: "Medium", comment: "Priority of a reminder.")
        case .high: String(localized: "High", comment: "Priority of a reminder.")
        }
    }

    var sentence: String {
        switch self {
        case .none: String(localized: "No priority")
        case .low: String(localized: "Low priority")
        case .medium: String(localized: "Medium priority")
        case .high: String(localized: "High priority")
        }
    }

    /// Exclamation marks matching Apple Reminders priority display ("!", "!!", "!!!").
    var marks: String {
        switch self {
        case .none: ""
        case .low: "!"
        case .medium: "!!"
        case .high: "!!!"
        }
    }
}

nonisolated extension LayoutItem {
    /// Maps a reminder entry to a layout item. Untimed entries sort before timed events,
    /// with carried-over overdue reminders first (oldest at the top).
    init(_ entry: ReminderEntry, in context: DateContext) {
        let startMs: Int64
        if entry.minute != nil, let dueMs = entry.reminder.dueMs {
            startMs = dueMs
        } else {
            let daysLate =
                entry.isCarried ? entry.reminder.due?.day.distance(to: entry.day) ?? 0 : 0
            startMs = context.start(of: entry.day).ms - Int64(max(daysLate, 0))
        }
        self.init(
            id: entry.id, days: entry.day...entry.day, isBar: false, startMs: startMs)
    }
}
