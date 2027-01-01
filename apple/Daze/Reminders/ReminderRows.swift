import DazeFFI
import SwiftUI

/// List row for a reminder in the agenda, day overflow popover, or iOS day view.
/// Expands inline when opened unless an `opening` handler is provided.
struct ReminderRow: View {
    @Environment(AppModel.self) private var model
    @State private var isHovered = false

    let entry: ReminderEntry
    let anchor: DetailPresentation.Anchor
    /// Optional override to open the reminder externally instead of expanding inline.
    var opening: (() -> Void)?

    var body: some View {
        let isOpen =
            model.reminders.openDetail == ReminderModel.Detail(entryID: entry.id, anchor: anchor)
        let isSelected = model.reminders.selectedID == entry.id
        Group {
            if isOpen {
                ReminderDetails(reminder: entry.reminder, font: Theme.Typeface.openTitle)
                    .padding(.horizontal, Theme.Agenda.margin)
                    .padding(.vertical, 14)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(.dazeCard, in: .rect(cornerRadius: 20))
                    .overlay {
                        RoundedRectangle(cornerRadius: 20).strokeBorder(.dazeLine, lineWidth: 1)
                    }
                    .contentShape(.rect(cornerRadius: 20))
                    .onTapGesture { model.reminders.openDetail = nil }
                    .padding(.vertical, 3)
                    .accessibilityElement(children: .contain)
                    .accessibilityAction(.escape) { model.reminders.openDetail = nil }
                    .transition(.opensInPlace)
            } else {
                TimelineView(.everyMinute) { timeline in
                    let look = ReminderLook(entry.reminder, in: model, at: timeline.date)
                    line(look, isSelected: isSelected)
                        .reminderAccessibility(entry, look: look, isSelected: isSelected, open: open)
                }
                .onTapGesture {
                    // Touch screens have no double-click, so open immediately.
                    #if os(macOS)
                        model.click(entry, count: currentClickCount, anchor: anchor)
                    #else
                        open()
                    #endif
                }
                .contextMenu { ReminderMenuItems(reminder: entry.reminder, open: open) }
                .transition(.opacity)
            }
        }
    }

    private func open() {
        if let opening { opening() } else { model.open(entry, at: anchor) }
    }

    private func line(_ look: ReminderLook, isSelected: Bool) -> some View {
        HStack(spacing: 0) {
            ReminderCheck(
                hex: entry.reminder.color, isOn: look.isDone, size: Theme.Reminder.listCheck)
                .padding(.leading, Theme.Agenda.margin)
                .padding(.trailing, 10)
                .frame(minHeight: Theme.Agenda.row)
                .contentShape(.rect)
                .onTapGesture { model.reminders.toggle(entry.reminder) }
            Text(entry.reminder.displayTitle)
                .fontWeight(.semibold)
                .strikethrough(look.isDone)
                .foregroundStyle(look.isDone ? .dazeMuted : .dazeInk)
                #if os(macOS)
                    .lineLimit(1)
                    .help(entry.reminder.displayTitle)
                #endif
            Spacer(minLength: Theme.Space.s)
            trailing(look)
        }
        .padding(.trailing, Theme.Agenda.margin)
        .frame(minHeight: Theme.Agenda.row)
        .background {
            Pill().fill(.dazeInk.opacity(isSelected ? 0.09 : isHovered ? 0.05 : 0))
                .animation(Theme.Motion.hover, value: isHovered)
                .animation(Theme.Motion.hover, value: isSelected)
        }
        .contentShape(.rect)
        .onHover { isHovered = $0 }
    }

    @ViewBuilder private func trailing(_ look: ReminderLook) -> some View {
        HStack(spacing: Theme.Space.xs) {
            if look.isOverdue { Icon(.alert, size: 14) }
            if let note = entry.note(in: model.clock.context) {
                Text(note).monospacedDigit()
            }
        }
        .font(Theme.Typeface.note)
        .foregroundStyle(look.isOverdue ? .dazeDanger : .dazeMuted)
        .fixedSize()
    }
}

/// Agenda section listing a day's reminders. For today, also includes carried-over overdue
/// reminders and a collapsible section for undated reminders.
struct AgendaReminders: View {
    @Environment(AppModel.self) private var model

    let day: Day
    var anchor = DetailPresentation.Anchor.agenda
    /// Keeps the heading in view and scrolls to it when clicked; nil for an ordinary heading.
    var pin: Pin?

    struct Pin {
        @Binding var position: PinnedHeading?
        let scroll: () -> Void
    }
    /// Opens a reminder elsewhere instead of expanding its row.
    var opening: ((ReminderView) -> Void)?

    var body: some View {
        let reminders = model.reminders
        let isToday = day == model.clock.today
        let dated = Self.dated(on: day, in: model)
        let undated = isToday ? reminders.overview.undated : []
        if !dated.isEmpty || !undated.isEmpty {
            VStack(alignment: .leading, spacing: 0) {
                if !dated.isEmpty {
                    let count = dated.count { !reminders.isCompleted($0.reminder) }
                    if let pin, count > 0 {
                        PinnedRemindersHeading(
                            count: count, position: pin.$position, scroll: pin.scroll)
                    } else {
                        heading("Reminders")
                    }
                    ForEach(dated) { row($0) }
                }
                if !undated.isEmpty {
                    Button {
                        Theme.Motion.run { reminders.showsUndated.toggle() }
                    } label: {
                        HStack(spacing: Theme.Space.xs) {
                            Text("No due date")
                            Text(undated.count, format: .number).foregroundStyle(.dazeFaint)
                            Icon(.down, size: 14)
                                .rotationEffect(.degrees(reminders.showsUndated ? 180 : 0))
                        }
                        .font(Theme.Typeface.strong)
                        .foregroundStyle(.dazeMuted)
                        .padding(.horizontal, Theme.Agenda.margin)
                        .frame(minHeight: Theme.Agenda.row)
                        .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Reminders without a due date")
                    .accessibilityValue(reminders.showsUndated ? Text("Shown") : Text("Hidden"))
                    if reminders.showsUndated {
                        ForEach(undated.map { ReminderEntry($0, on: day) }) { row($0) }
                            .transition(.opacity)
                    }
                }
            }
            .padding(.top, Theme.Space.m)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Reminders")
        }
    }

    private func row(_ entry: ReminderEntry) -> some View {
        ReminderRow(
            entry: entry, anchor: anchor,
            opening: opening.map { open in { open(entry.reminder) } })
    }

    private func heading(_ title: LocalizedStringKey) -> some View {
        Text(title)
            .font(Theme.Typeface.strong)
            .foregroundStyle(.dazeMuted)
            .padding(.horizontal, Theme.Agenda.margin)
            .frame(minHeight: Theme.Agenda.row)
            .accessibilityAddTraits(.isHeader)
    }

    /// Returns dated reminders for `day`, using the overview for today regardless of loaded range.
    static func dated(on day: Day, in model: AppModel) -> [ReminderEntry] {
        let reminders = model.reminders
        guard day == model.clock.today else {
            return reminders.entries(in: day..<day + 1, today: model.clock.today)
        }
        return ReminderEntry.entries(
            due: reminders.overview.today, overdue: reminders.overview.overdue, in: day..<day + 1,
            today: day)
    }
}
