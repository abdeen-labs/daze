import DazeFFI
import SwiftUI

/// Circular completion checkbox tinted with the reminder list color.
struct ReminderCheck: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

    let hex: String
    let isOn: Bool
    var size = Theme.Reminder.check

    var body: some View {
        let color = EventPalette(hex: hex, colorScheme, contrast).mark.color
        CheckFace(
            isOn: isOn, line: color, lineWidth: Theme.Reminder.checkLine * scale, fill: color,
            mark: .dazeCard, markSize: size * 0.74)
        .frame(width: size * scale, height: size * scale)
        .accessibilityHidden(true)
    }
}

/// Display context for a reminder chip, determining checkbox insets so it aligns with surrounding
/// events.
enum ReminderPlace {
    case grid, allDay, month

    /// Leading inset before the checkbox; in month view, centers it under event dots.
    var beforeCheck: CGFloat {
        switch self {
        case .grid: Theme.Space.s
        case .allDay: Theme.Event.barInset
        case .month: 1
        }
    }

    var afterCheck: CGFloat { self == .month ? Theme.Space.xs : Theme.Space.s }
}

/// Single-line reminder chip with checkbox, title, and optional time/date note.
/// Intentionally uncolored so it remains visually distinct from calendar events.
struct ReminderChip: View {
    @Environment(\.gridDensity) private var density

    let entry: ReminderEntry
    let isDone: Bool
    let isOverdue: Bool
    /// Due time, or original due date for carried-over overdue reminders. Hidden when space is tight.
    let note: String?
    /// Adds a card fill and border so the chip reads clearly over the time grid and events.
    var isRaised = false
    var isSelected = false
    var place = ReminderPlace.grid
    var toggle: (() -> Void)?

    var body: some View {
        ViewThatFits(in: .horizontal) {
            if density == .regular {
                line(note: note, isFixed: true)
                line(note: nil, isFixed: false)
            }
            narrowLine
            check(before: 0, after: 0).frame(maxWidth: .infinity)
        }
        .font(density.eventFont)
        .lineLimit(1)
        .padding(.trailing, density == .compact ? 0 : Theme.Space.s)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .opacity(isDone ? Theme.Reminder.doneOpacity : 1)
        .animation(Theme.Motion.slide, value: isDone)
        .background {
            if isRaised {
                Pill().fill(.dazeCard).strokeBorder(.dazeLine, lineWidth: 1)
            }
            Pill().fill(.dazeInk.opacity(isRaised || !isSelected ? 0 : 0.07))
                .strokeBorder(.dazeAccent, lineWidth: Theme.Event.outline)
                .opacity(isSelected ? 1 : 0)
                .animation(Theme.Motion.hover, value: isSelected)
        }
        .hoverShade(Pill())
        .contentShape(Pill())
    }

    private func line(note: String?, isFixed: Bool) -> some View {
        HStack(spacing: 0) {
            check(before: place.beforeCheck, after: place.afterCheck)
            Text(entry.reminder.displayTitle)
                .fontWeight(.semibold)
                .strikethrough(isDone)
                .foregroundStyle(isDone ? .dazeMuted : .dazeInk)
                .fixedSize(horizontal: isFixed, vertical: false)
                .frame(idealWidth: isFixed ? nil : Theme.Event.legibleWidth, alignment: .leading)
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

    /// As much of the title as fits beside the checkbox, fading out. Narrower still, such as next to
    /// another event in a phone's week, there is room for the checkbox alone.
    private var narrowLine: some View {
        HStack(spacing: 0) {
            check(
                before: density == .compact ? 3 : place.beforeCheck,
                after: density == .compact ? 3 : place.afterCheck)
            Text(entry.reminder.displayTitle)
                .fontWeight(.semibold)
                .strikethrough(isDone)
                .foregroundStyle(isDone ? .dazeMuted : isOverdue ? .dazeDanger : .dazeInk)
                .fadesEnd(of: entry.reminder.displayTitle, leastWidth: 2 * GridDensity.textFade)
        }
    }

    /// Expands the tap target to the full padding around the checkbox. In compact columns a tap
    /// anywhere opens the reminder, because the checkbox is too small to hit on purpose.
    private func check(before: CGFloat, after: CGFloat) -> some View {
        ReminderCheck(hex: entry.reminder.color, isOn: isDone, size: density.check)
            .padding(.leading, before)
            .padding(.trailing, after)
            .frame(maxHeight: .infinity)
            .contentShape(.rect)
            .gesture(
                TapGesture().onEnded { toggle?() },
                isEnabled: density == .regular && toggle != nil)
    }
}

/// Snapshot of a reminder's completion and overdue visual state at a given timestamp.
struct ReminderLook {
    let isDone: Bool
    let isOverdue: Bool

    init(_ reminder: ReminderView, in model: AppModel, at date: Date = .now) {
        isDone = model.reminders.isCompleted(reminder)
        isOverdue = model.reminders.isOverdue(reminder, nowMs: model.clock.now(date).ms)
    }
}

extension ReminderEntry {
    /// Trailing label: due time, or original due date when carried over to today.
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
    /// Combines a reminder into a single toggle accessibility element with secondary actions.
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
            Button(model.reminders.isCompleted(reminder) ? "Mark as incomplete" : "Mark as completed") {
                model.reminders.toggle(reminder)
            }
            Divider()
            Button("Edit…") { model.edit(reminder) }
            Divider()
            Button("Delete…", role: .destructive) { model.delete(reminder) }
        }
    }
}

/// Day context-menu button for creating a reminder; hidden until Reminders is connected.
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
    /// Calendar reminder chip for month, all-day, and time-grid views on macOS.
    struct CalendarReminder: View {
        @Environment(AppModel.self) private var model
        /// Drag session provided by day and week views.
        @Environment(GridDragSession.self) private var session: GridDragSession?

        let entry: ReminderEntry
        let anchor: DetailPresentation.Anchor
        var isRaised = false
        var place = ReminderPlace.grid

        var body: some View {
            let reminder = entry.reminder
            let isSelected = model.reminders.selectedID == entry.id
            TimelineView(.everyMinute) { timeline in
                let look = ReminderLook(reminder, in: model, at: timeline.date)
                ReminderChip(
                    entry: entry, isDone: look.isDone, isOverdue: look.isOverdue,
                    note: entry.note(in: model.clock.context), isRaised: isRaised,
                    isSelected: isSelected, place: place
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
    /// Calendar reminder chip for month, all-day, and time-grid views on iOS.
    struct CalendarReminder: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(GridDragSession.self) private var session: GridDragSession?

        let entry: ReminderEntry
        var isRaised = false
        var place = ReminderPlace.grid

        var body: some View {
            let reminder = entry.reminder
            TimelineView(.everyMinute) { timeline in
                let look = ReminderLook(reminder, in: model, at: timeline.date)
                ReminderChip(
                    entry: entry, isDone: look.isDone, isOverdue: look.isOverdue,
                    note: entry.note(in: model.clock.context), isRaised: isRaised,
                    place: place
                ) {
                    guard session?.drag == nil else { return }
                    model.reminders.toggle(reminder)
                }
                .reminderAccessibility(entry, look: look, open: open)
            }
            .opacity(session?.reminder?.id == entry.id ? Theme.Event.draggedOpacity : 1)
            .onTapGesture {
                // Ignore the tap if a drag is active.
                guard session?.drag == nil else { return }
                open()
            }
        }

        private func open() { phone.open(entry.reminder) }
    }
#endif
