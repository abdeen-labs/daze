import DazeFFI
import SwiftUI

/// The round checkbox of a reminder, in the color of its list.
struct ReminderCheck: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

    let hex: String
    let isOn: Bool
    var size = Theme.Reminder.check

    var body: some View {
        let color = EventPalette(hex: hex, colorScheme, contrast).mark.color
        ZStack {
            if isOn {
                Circle().fill(color)
                Icon(.check, size: size * 0.74).foregroundStyle(.dazeCard)
            } else {
                Circle().strokeBorder(color, lineWidth: Theme.Reminder.checkLine * scale)
            }
        }
        .frame(width: size * scale, height: size * scale)
        .accessibilityHidden(true)
    }
}

/// A reminder on one line: a checkbox, the title, and what more fits. It has no fill of the
/// list's color, so that it can't be taken for an event.
struct ReminderChip: View {
    let entry: ReminderEntry
    let isDone: Bool
    let isOverdue: Bool
    /// The time, or for an overdue reminder in today's list its date. Left out where the
    /// title needs the room.
    let note: String?
    /// Gives it a background and an outline, to stand on the time grid and over events.
    var isRaised = false
    var isSelected = false
    /// Leaves out everything but the checkbox, for a day that is mostly off screen.
    var isPeek = false
    var toggle: (() -> Void)?

    var body: some View {
        ViewThatFits(in: .horizontal) {
            line(note: note, isFixed: true)
            line(note: nil, isFixed: false)
        }
        .font(Theme.Typeface.event)
        .lineLimit(1)
        .padding(.trailing, Theme.Space.s)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .opacity(isDone ? Theme.Reminder.doneOpacity : 1)
        .background {
            if isRaised {
                Pill().fill(.dazeCard).strokeBorder(.dazeLine, lineWidth: 1)
            }
            if isSelected {
                Pill().fill(.dazeInk.opacity(isRaised ? 0 : 0.07))
                    .strokeBorder(.dazeAccent, lineWidth: Theme.Event.outline)
            }
        }
        .contentShape(Pill())
    }

    private func line(note: String?, isFixed: Bool) -> some View {
        HStack(spacing: 0) {
            check
            if !isPeek {
                Text(entry.reminder.displayTitle)
                    .fontWeight(.semibold)
                    .strikethrough(isDone)
                    .foregroundStyle(isDone ? .dazeMuted : .dazeInk)
                    .fixedSize(horizontal: isFixed, vertical: false)
                Spacer(minLength: isFixed ? Theme.Space.s : 0)
                if isOverdue {
                    Icon(.alert, size: 13)
                        .foregroundStyle(.dazeDanger)
                        .padding(.leading, Theme.Space.xxs)
                }
                if let note {
                    Text(note)
                        .monospacedDigit()
                        .foregroundStyle(isOverdue ? .dazeDanger : .dazeMuted)
                        .fixedSize()
                        .padding(.leading, Theme.Space.xs)
                }
            }
        }
    }

    /// The whole leading end takes the click, because the circle alone is small.
    private var check: some View {
        ReminderCheck(hex: entry.reminder.color, isOn: isDone)
            .padding(.leading, isRaised ? Theme.Space.s : Theme.Space.xs)
            .padding(.trailing, Theme.Space.s)
            .frame(maxHeight: .infinity)
            .contentShape(.rect)
            .onTapGesture { toggle?() }
    }
}

/// How a reminder looks at a moment. Derived in one place for every view that shows one.
struct ReminderLook {
    let isDone: Bool
    let isOverdue: Bool

    init(_ reminder: ReminderView, in model: AppModel, at date: Date = .now) {
        isDone = model.reminders.isCompleted(reminder)
        isOverdue = model.reminders.isOverdue(reminder, nowMs: model.clock.now(date).ms)
    }
}

extension ReminderEntry {
    /// The time it is due, or the date it was due for one that is carried over to today.
    func note(in context: DateContext) -> String? {
        guard isCarried, let due = reminder.due else {
            return minute.map(context.shortTimeOfDay)
        }
        return context.format(due.day, context.style.month(.abbreviated).day())
    }
}

nonisolated extension DateContext {
    /// "9 AM", or "9:30 AM".
    func shortTimeOfDay(minute: Int) -> String {
        let clock = DateContext(
            timeZone: .gmt, locale: calendar.locale ?? .current,
            firstWeekday: calendar.firstWeekday)
        return clock.compactTime(ms: Int64(minute) * 60_000)
    }
}

// MARK: - Interaction

extension View {
    /// One accessibility element for a reminder: a checkbox with its title. Everything else
    /// is an action.
    func reminderAccessibility(
        _ entry: ReminderEntry, look: ReminderLook, isSelected: Bool = false,
        open: @escaping () -> Void
    ) -> some View {
        modifier(
            ReminderAccessibility(entry: entry, look: look, isSelected: isSelected, open: open))
    }
}

private struct ReminderAccessibility: ViewModifier {
    @Environment(AppModel.self) private var model

    let entry: ReminderEntry
    let look: ReminderLook
    let isSelected: Bool
    let open: () -> Void

    func body(content: Content) -> some View {
        let reminder = entry.reminder
        content
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(reminder.displayTitle)
            .accessibilityValue(value)
            .accessibilityAddTraits(isSelected ? [.isToggle, .isSelected] : .isToggle)
            .accessibilityAction { model.reminders.toggle(reminder) }
            .accessibilityAction(named: "Show details", open)
            .accessibilityActions {
                if reminder.canEdit {
                    Button("Edit") { model.edit(reminder) }
                    Button("Delete") { model.delete(reminder) }
                }
            }
    }

    private var value: String {
        let state = look.isDone ? String(localized: "Completed") : String(localized: "Not completed")
        let rest = entry.reminder.accessibilityDescription(
            listName: model.reminders.list(id: entry.reminder.listId)?.title,
            today: model.clock.today, nowMs: model.clock.now().ms, in: model.clock.context)
        return rest.isEmpty ? state : "\(state), \(rest)"
    }
}

/// Context menu items for a reminder.
struct ReminderMenuItems: View {
    @Environment(AppModel.self) private var model

    let reminder: ReminderView
    let open: () -> Void

    var body: some View {
        Button("Open", action: open)
        if reminder.canEdit {
            Button(model.reminders.isCompleted(reminder) ? "Mark as not completed" : "Mark as completed") {
                model.reminders.toggle(reminder)
            }
            Divider()
            Button("Edit…") { model.edit(reminder) }
            Divider()
            Button("Delete…", role: .destructive) { model.delete(reminder) }
        }
    }
}

/// "New reminder" for the context menu of a day. Nothing until reminders are connected.
struct NewReminderItem: View {
    @Environment(AppModel.self) private var model

    let day: Day

    var body: some View {
        if model.reminders.isConnected {
            Button("New reminder") { model.createReminder(on: day) }
        }
    }
}

#if os(macOS)
    /// A reminder in the month, the all-day section, or the time grid.
    struct CalendarReminder: View {
        @Environment(AppModel.self) private var model
        /// Present in the day and week views, where reminders can be dragged.
        @Environment(GridDragSession.self) private var session: GridDragSession?

        let entry: ReminderEntry
        let anchor: DetailPresentation.Anchor
        var isRaised = false

        var body: some View {
            let reminder = entry.reminder
            let isSelected = model.reminders.selectedID == entry.id
            TimelineView(.everyMinute) { timeline in
                let look = ReminderLook(reminder, in: model, at: timeline.date)
                ReminderChip(
                    entry: entry, isDone: look.isDone, isOverdue: look.isOverdue,
                    note: entry.note(in: model.clock.context), isRaised: isRaised,
                    isSelected: isSelected
                ) {
                    model.reminders.toggle(reminder)
                }
                .reminderAccessibility(entry, look: look, isSelected: isSelected, open: open)
            }
            .opacity(session?.reminder?.id == entry.id ? Theme.Event.draggedOpacity : 1)
            .onTapGesture { model.click(entry, count: currentClickCount, anchor: anchor) }
            .contextMenu { ReminderMenuItems(reminder: reminder, open: open) }
            .sideCard(isPresented: isPresented) {
                ReminderCard(reminder: reminder).frame(width: Theme.Card.width)
            }
            .help(reminder.displayTitle)
        }

        private func open() { model.open(entry, at: anchor) }

        private var isPresented: Binding<Bool> {
            let own = ReminderModel.Detail(entryID: entry.id, anchor: anchor)
            return Binding {
                model.reminders.openDetail == own
            } set: { shown in
                if !shown, model.reminders.openDetail == own { model.reminders.openDetail = nil }
            }
        }
    }
#else
    /// A reminder in the month, the all-day row, or the time grid.
    struct CalendarReminder: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(GridDragSession.self) private var session: GridDragSession?

        let entry: ReminderEntry
        var isRaised = false
        /// In the narrow column of the next day, which another page owns.
        var isPeek = false

        var body: some View {
            let reminder = entry.reminder
            TimelineView(.everyMinute) { timeline in
                let look = ReminderLook(reminder, in: model, at: timeline.date)
                ReminderChip(
                    entry: entry, isDone: look.isDone, isOverdue: look.isOverdue,
                    note: entry.note(in: model.clock.context), isRaised: isRaised, isPeek: isPeek
                ) {
                    guard session?.drag == nil else { return }
                    if isPeek { phone.openDay(entry.day) } else { model.reminders.toggle(reminder) }
                }
                .reminderAccessibility(entry, look: look, open: open)
            }
            .opacity(session?.reminder?.id == entry.id ? Theme.Event.draggedOpacity : 1)
            .onTapGesture {
                // Ignore the tap if a drag is active.
                guard session?.drag == nil else { return }
                if isPeek { phone.openDay(entry.day) } else { open() }
            }
            .accessibilityHidden(isPeek)
        }

        private func open() { phone.open(entry.reminder) }
    }
#endif
