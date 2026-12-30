import DazeFFI
import Foundation

/// A reminder at one place in the calendar. An overdue one has two: its due date, and today.
nonisolated struct ReminderEntry: Equatable, Identifiable, Sendable {
    let reminder: ReminderView
    let day: Day
    /// Shown on `day`, today, because it was due on an earlier one.
    let isCarried: Bool

    var id: String { "reminder/\(reminder.id)/\(reminder.key)/\(isCarried ? "today" : "due")" }

    /// Minutes after midnight if it belongs in the time grid. Nil in the all-day section.
    var minute: Int? { isCarried ? nil : reminder.due?.minute }

    init(_ reminder: ReminderView, on day: Day, isCarried: Bool = false) {
        self.reminder = reminder
        self.day = day
        self.isCarried = isCarried
    }

    /// The entry a reminder has on its own due date. Nil without one.
    init?(due reminder: ReminderView) {
        guard let day = reminder.due?.day else { return nil }
        self.init(reminder, on: day)
    }

    /// Everything that shows in `days`: what is due then, and on today what was due before it.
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

    /// Minutes after midnight. Nil for a date without a time.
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
            ? String(localized: "Untitled", comment: "Shown for an event that has no title.")
            : title
    }

    /// Whether it is late at this time. A date counts as late once its day is over.
    func isOverdue(nowMs: Int64) -> Bool {
        !isCompleted && overdueMs.map { $0 <= nowMs } ?? false
    }

    /// The due date as "Today", "Yesterday, 9:00 AM" or "Mon, Jan 11, 9:00 AM".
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
            comment: "Event date followed by time.")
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

    /// "!", "!!" or "!!!", as in the Reminders app.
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
    /// A line on its day. One without a time comes before that day's timed events, and the
    /// overdue ones come first, the oldest at the top.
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
