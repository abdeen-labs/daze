#if DEBUG
    import DazeFFI
    import Foundation

    /// In-memory sample reminders (alarms are omitted since the UI does not display them).
    nonisolated struct SampleReminders {
        struct Item {
            var id: String
            var list: String
            var title: String
            var day: Day?
            var minute: Int?
            var notes: String?
            var url: String?
            var repeats = RepeatView.none
            var priority = ReminderPriorityView.none
            var completedMs: Int64?

            var key: String {
                repeats == .none ? "" : "\(day?.number ?? 0)/\(minute.map(String.init) ?? "")"
            }

            /// Computes the next due day for a repeating sample reminder (ignores weekday
            /// constraints).
            func nextDay() -> Day? {
                guard case .rule(let rule) = repeats, let day else { return nil }
                let count = Int(rule.interval)
                return switch rule.frequency {
                case .daily: day + count
                case .weekly: day + 7 * count
                case .monthly: day.adding(months: count)
                case .yearly: day.adding(months: 12 * count)
                }
            }
        }

        var lists: [ReminderListView] = []
        var items: [Item] = []
        var showsCompleted = false

        mutating func fill(today: Day, now: Date) {
            lists = [
                .sample(id: "reminders", "Reminders", "#1A73E8", isDefault: true),
                .sample(id: "groceries", "Groceries", "#33B679"),
                .sample(id: "work-list", "Work", "#F4511E"),
                .sample(id: "shared", "Neighborhood", "#8E24AA", canEdit: false),
            ]
            func rule(_ frequency: FrequencyView) -> RepeatView {
                .rule(
                    rule: RepeatRuleView(
                        frequency: frequency, interval: 1, weekdays: [], monthly: .dayOfMonth,
                        end: .never))
            }
            items = [
                Item(
                    id: "expenses", list: "work-list", title: "Send expense report",
                    day: today - 3, priority: .high),
                Item(
                    id: "passport", list: "reminders", title: "Renew passport", day: today - 1,
                    minute: 17 * 60, notes: "Photos are in the desk drawer.",
                    url: "https://travel.example.com/passport"),
                Item(
                    id: "plants", list: "reminders", title: "Water the plants", day: today,
                    repeats: rule(.weekly)),
                Item(id: "milk", list: "groceries", title: "Milk, eggs, and bread", day: today),
                Item(
                    id: "vitamins", list: "reminders", title: "Take vitamins", day: today,
                    minute: 8 * 60, repeats: rule(.daily)),
                Item(
                    id: "slides", list: "work-list", title: "Send slides to Priya", day: today,
                    minute: 10 * 60 + 30, priority: .medium),
                Item(
                    id: "call", list: "reminders", title: "Call the insurance company",
                    day: today, minute: 16 * 60 + 30),
                Item(
                    id: "invite", list: "work-list", title: "Invite the new designer",
                    day: today, minute: 16 * 60 + 30),
                Item(
                    id: "package", list: "reminders", title: "Pick up package", day: today,
                    minute: 9 * 60, completedMs: now.ms - 3_600_000),
                Item(id: "gift", list: "reminders", title: "Buy a gift for Mia", day: today + 1),
                Item(
                    id: "rent", list: "reminders", title: "Pay rent",
                    day: today.firstOfMonth.adding(months: 1), repeats: rule(.monthly),
                    priority: .high),
                Item(
                    id: "bins", list: "shared", title: "Take out the trash", day: today + 2,
                    minute: 19 * 60),
                Item(
                    id: "library", list: "reminders", title: "Return library books",
                    day: today - 2, completedMs: now.ms - 150_000_000),
                Item(id: "shelf", list: "reminders", title: "Fix the shelf in the hallway"),
                Item(id: "books", list: "reminders", title: "Books to read this year"),
            ]
        }

        func view(_ item: Item, in context: DateContext) -> ReminderView {
            let list = lists.first { $0.id == item.list }
            let due = item.day.map { ReminderDueView(day: $0, minute: item.minute) }
            let dueMs = item.day.map {
                context.date(on: $0, hour: (item.minute ?? 0) / 60, minute: (item.minute ?? 0) % 60).ms
            }
            return ReminderView(
                id: item.id, key: item.key, listId: item.list, title: item.title,
                color: list?.color ?? "#808080", due: due,
                dueMs: item.minute == nil ? nil : dueMs,
                overdueMs: item.minute == nil
                    ? item.day.map { context.start(of: $0 + 1).ms } : dueMs,
                isCompleted: item.completedMs != nil, repeats: item.repeats != .none,
                priority: item.priority, canEdit: list?.canEdit ?? false)
        }

        /// Visible reminders matching `isIncluded`, sorted by due day then time.
        func shown(in context: DateContext, _ isIncluded: (Item) -> Bool) -> [ReminderView] {
            let visible = Set(lists.filter(\.isVisible).map(\.id))
            return items.filter {
                visible.contains($0.list) && (showsCompleted || $0.completedMs == nil)
                    && isIncluded($0)
            }
            .sorted { ($0.day?.number ?? .max, $0.minute ?? -1) < ($1.day?.number ?? .max, $1.minute ?? -1) }
            .map { view($0, in: context) }
        }

        func index(_ id: String, key: String? = nil) throws -> Int {
            let index = items.firstIndex { $0.id == id && (key == nil || $0.key == key) }
            guard let index else { throw DazeError.NotFound(message: id) }
            return index
        }

        func editableIndex(_ id: String, key: String? = nil) throws -> Int {
            let index = try index(id, key: key)
            guard lists.contains(where: { $0.id == items[index].list && $0.canEdit }) else {
                throw DazeError.ReadOnly(message: items[index].list)
            }
            return index
        }
    }

    nonisolated extension ReminderListView {
        fileprivate static func sample(
            id: String, _ title: String, _ color: String, canEdit: Bool = true,
            isDefault: Bool = false
        ) -> ReminderListView {
            ReminderListView(
                id: id, title: title, color: color, accountId: "icloud", account: "iCloud",
                canEdit: canEdit, isVisible: true, isDefault: isDefault)
        }
    }

    nonisolated extension SampleEngine {
        func setSystemReminders(store: any SystemReminderStore) {}
        func systemRemindersChanged() {}

        func reminderSettings() throws -> ReminderSettings {
            read {
                ReminderSettings(
                    lists: $0.reminders.lists, showsCompleted: $0.reminders.showsCompleted)
            }
        }

        func setReminderListVisible(listId: String, isVisible: Bool) throws {
            change(reminders: true) { state in
                for index in state.reminders.lists.indices
                where state.reminders.lists[index].id == listId {
                    state.reminders.lists[index].isVisible = isVisible
                }
            }
        }

        func setDefaultReminderList(listId: String?) throws {
            change(reminders: true) { state in
                for index in state.reminders.lists.indices {
                    state.reminders.lists[index].isDefault =
                        state.reminders.lists[index].id == listId ?? "reminders"
                }
            }
        }

        func setShowsCompletedReminders(shows: Bool) throws {
            change(reminders: true) { $0.reminders.showsCompleted = shows }
        }

        func reminders(first: LocalDate, end: LocalDate) throws -> [ReminderView] {
            let days = Day(first)..<Day(end)
            return read { state in
                state.reminders.shown(in: state.context) { $0.day.map(days.contains) ?? false }
            }
        }

        func reminderOverview() throws -> ReminderOverview {
            read { state in
                let today = state.context.day(at: state.now ?? .now)
                func shown(_ isIncluded: (SampleReminders.Item) -> Bool) -> [ReminderView] {
                    state.reminders.shown(in: state.context, isIncluded)
                }
                return ReminderOverview(
                    overdue: shown { $0.completedMs == nil && $0.day.map { $0 < today } ?? false },
                    today: shown { $0.day == today },
                    undated: shown { $0.day == nil && $0.completedMs == nil })
            }
        }

        func searchReminders(query: String, limit: UInt32) throws -> [ReminderView] {
            let words = query.split(whereSeparator: \.isWhitespace)
            guard !words.isEmpty else { return [] }
            return read { state in
                let found = state.reminders.shown(in: state.context) { item in
                    words.allSatisfy { word in
                        [item.title, item.notes].contains {
                            $0?.localizedStandardContains(word) == true
                        }
                    }
                }
                return Array(found.prefix(Int(limit)))
            }
        }

        func reminderDetail(id: String) throws -> ReminderDetail {
            try read { state in
                let item = state.reminders.items[try state.reminders.index(id)]
                return ReminderDetail(
                    reminder: state.reminders.view(item, in: state.context), notes: item.notes,
                    url: item.url, repeat: item.repeats, completedMs: item.completedMs)
            }
        }

        func draftForNewReminder(due: ReminderDueView?) throws -> ReminderDraft {
            try read { state in
                guard let list = state.reminders.lists.first(where: \.isDefault) else {
                    throw DazeError.NotFound(message: "no list")
                }
                return ReminderDraft(
                    id: nil, key: "", listId: list.id, title: "", notes: nil, url: nil, due: due,
                    repeat: .none, priority: .none)
            }
        }

        func draftForReminder(id: String) throws -> ReminderDraft {
            try read { state in
                let item = state.reminders.items[try state.reminders.editableIndex(id)]
                return ReminderDraft(
                    id: id, key: item.key, listId: item.list, title: item.title, notes: item.notes,
                    url: item.url,
                    due: item.day.map { ReminderDueView(day: $0, minute: item.minute) },
                    repeat: item.repeats, priority: item.priority)
            }
        }

        func saveReminder(draft: ReminderDraft, original: ReminderDraft?) throws -> String {
            try change(reminders: true) { state in
                let index: Int
                if let id = draft.id {
                    index = try state.reminders.editableIndex(id, key: draft.key)
                } else {
                    index = state.reminders.items.count
                    state.reminders.items.append(
                        .init(id: state.makeID("reminder"), list: draft.listId, title: ""))
                }
                var item = state.reminders.items[index]
                (item.list, item.title) = (draft.listId, draft.title)
                (item.notes, item.url) = (draft.notes, draft.url)
                (item.day, item.minute) = (draft.due?.day, draft.due?.minute)
                (item.repeats, item.priority) = (draft.repeat, draft.priority)
                state.reminders.items[index] = item
                return item.id
            }
        }

        func rescheduleReminder(id: String, key: String, due: ReminderDueView) throws {
            try change(reminders: true) { state in
                let index = try state.reminders.editableIndex(id, key: key)
                state.reminders.items[index].day = due.day
                state.reminders.items[index].minute = due.minute
            }
        }

        func setReminderCompleted(id: String, key: String, isCompleted: Bool) throws {
            try change(reminders: true) { state in
                let index = try state.reminders.editableIndex(id, key: key)
                let nowMs = (state.now ?? .now).ms
                guard isCompleted, let next = state.reminders.items[index].nextDay() else {
                    state.reminders.items[index].completedMs = isCompleted ? nowMs : nil
                    return
                }
                // Mirror EventKit behavior: advance the repeating item and record a completed copy.
                var copy = state.reminders.items[index]
                copy.id = state.makeID("completed")
                copy.repeats = .none
                copy.completedMs = nowMs
                state.reminders.items.append(copy)
                state.reminders.items[index].day = next
            }
        }

        func deleteReminder(id: String) throws {
            _ = try change(reminders: true) { state in
                state.reminders.items.remove(at: try state.reminders.editableIndex(id))
            }
        }
    }
#endif
