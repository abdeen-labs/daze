import DazeFFI
import SwiftUI

/// A reminder in a list: the agenda, a day's "more" list, or the selected day on iPhone. It
/// opens in place, as events do there.
struct ReminderRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var isHovered = false

    let entry: ReminderEntry
    let anchor: DetailPresentation.Anchor
    /// Opens it elsewhere instead of in place.
    var opening: (() -> Void)?

    var body: some View {
        let isOpen =
            model.reminders.openDetail == ReminderModel.Detail(entryID: entry.id, anchor: anchor)
        let isSelected = model.reminders.selectedID == entry.id
        Group {
            if isOpen {
                ReminderDetails(reminder: entry.reminder, font: Theme.Typeface.openTitle)
                    .padding(14)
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
                    .transition(.opacity)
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
        .animation(reduceMotion ? nil : Theme.Motion.slide, value: isOpen)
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
            if isSelected || isHovered {
                Pill().fill(.dazeInk.opacity(isSelected ? 0.09 : 0.05))
            }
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

/// The reminders of one day in the agenda. Today has the overdue ones too, and those without
/// a date behind a button.
struct AgendaReminders: View {
    @Environment(AppModel.self) private var model

    let day: Day
    var anchor = DetailPresentation.Anchor.agenda

    var body: some View {
        let reminders = model.reminders
        let isToday = day == model.clock.today
        let dated = Self.dated(on: day, in: model)
        let undated = isToday ? reminders.overview.undated : []
        if !dated.isEmpty || !undated.isEmpty {
            VStack(alignment: .leading, spacing: 0) {
                if !dated.isEmpty {
                    heading("Reminders")
                    ForEach(dated) { ReminderRow(entry: $0, anchor: anchor) }
                }
                if !undated.isEmpty {
                    Button {
                        reminders.showsUndated.toggle()
                    } label: {
                        HStack(spacing: Theme.Space.xs) {
                            Text("No due date")
                            Text(undated.count, format: .number).foregroundStyle(.dazeFaint)
                            Icon(reminders.showsUndated ? .up : .down, size: 14)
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
                        ForEach(undated.map { ReminderEntry($0, on: day) }) {
                            ReminderRow(entry: $0, anchor: anchor)
                        }
                    }
                }
            }
            .padding(.top, Theme.Space.m)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Reminders")
        }
    }

    private func heading(_ title: LocalizedStringKey) -> some View {
        Text(title)
            .font(Theme.Typeface.strong)
            .foregroundStyle(.dazeMuted)
            .padding(.horizontal, Theme.Agenda.margin)
            .frame(minHeight: Theme.Agenda.row)
            .accessibilityAddTraits(.isHeader)
    }

    /// Today's come from the overview, which is there whatever days are on screen.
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
