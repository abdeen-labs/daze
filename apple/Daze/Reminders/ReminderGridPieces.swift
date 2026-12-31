import DazeFFI
import SwiftUI

/// Timed reminder chips for day and week views, placed inside a `TimeGridLayout`.
struct ReminderGridChips: View {
    let placed: [ReminderStacks.Placed]
    let days: Range<Day>
    var peekDay: Day?

    var body: some View {
        ForEach(placed) { placed in
            Group {
                if placed.isMore {
                    MoreReminders(entries: placed.entries, day: placed.day)
                } else {
                    let entry = placed.entries[0]
                    #if os(macOS)
                        CalendarReminder(entry: entry, anchor: .block(day: placed.day), isRaised: true)
                            .dragsReminder(entry, isInGrid: true)
                    #else
                        CalendarReminder(
                            entry: entry, isRaised: true, isPeek: placed.day == peekDay)
                    #endif
                }
            }
            .timeGridSlot(.reminder(placed))
            .accessibilitySortPriority(priority(placed))
            .accessibilityHidden(placed.day == peekDay)
        }
    }

    /// Sorts reminders just after events at the same timestamp for accessibility navigation.
    private func priority(_ placed: ReminderStacks.Placed) -> Double {
        let minute = placed.entries[0].minute ?? 0
        return Double(placed.day.distance(to: days.upperBound) * 10_000 - minute) - 0.5
    }
}

/// Overflow chip representing stacked reminders that do not fit individually.
private struct MoreReminders: View {
    @Environment(AppModel.self) private var model
    @State private var isOpen = false

    let entries: [ReminderEntry]
    let day: Day

    var body: some View {
        Button {
            model.closePopovers()
            isOpen = true
        } label: {
            Text("\(entries.count) more", comment: "Overflow indicator for hidden reminders on a day.")
                .font(Theme.Typeface.event)
                .fontWeight(.semibold)
                .foregroundStyle(.dazeInk)
                .lineLimit(1)
                .padding(.horizontal, Theme.Space.m)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                .background {
                    let isSelected = entries.contains { $0.id == model.reminders.selectedID }
                    Pill().fill(.dazeCard).strokeBorder(
                        isSelected ? .dazeAccent : .dazeLine,
                        lineWidth: isSelected ? Theme.Event.outline : 1)
                }
                .contentShape(Pill())
        }
        .buttonStyle(.plain)
        .floating(isPresented: $isOpen) {
            VStack(spacing: 0) {
                ForEach(entries) { ReminderRow(entry: $0, anchor: .list(day: day)) }
            }
            .padding(Theme.Space.s)
            .frame(width: Theme.Agenda.width)
            .background(.dazeCard)
        }
        // Open the overflow popover when keyboard navigation targets a hidden reminder.
        .onChange(of: model.reminders.openDetail) { _, detail in
            guard let detail, detail.anchor == .block(day: day),
                entries.contains(where: { $0.id == detail.entryID })
            else { return }
            isOpen = true
            model.reminders.openDetail = ReminderModel.Detail(
                entryID: detail.entryID, anchor: .list(day: day))
        }
        .accessibilityLabel(
            Text("^[\(entries.count) more reminder](inflect: true)", comment: "VoiceOver: count of hidden reminders."))
    }
}

/// Floating preview of a reminder dragged over the time grid.
struct ReminderDragPreview: View {
    @Environment(AppModel.self) private var model
    @Environment(GridDragSession.self) private var session

    let days: Range<Day>
    let hourHeight: CGFloat

    var body: some View {
        if let entry = session.reminder, let shown = session.reminderDrag?.shown,
            let minute = shown.minute, days.contains(shown.day)
        {
            let moved = ReminderEntry(entry.reminder, on: shown.day)
            let height = Theme.Reminder.gridChip
            let y = min(
                TimeGridGeometry(days: days, width: 0, hourHeight: hourHeight).y(minute: minute),
                24 * hourHeight - height)
            ReminderChip(
                entry: moved, isDone: false, isOverdue: false,
                note: model.clock.context.timeOfDay(minute: minute), isRaised: true,
                isSelected: true)
                .shadow(color: .black.opacity(0.25), radius: 4, y: 1)
                .timeGridSlot(.reminder(.init(moved, y: y, height: height)))
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }
}

/// Preview of a reminder dragged over the all-day section.
struct AllDayReminderPreview: View {
    @Environment(GridDragSession.self) private var session

    let row: WeekLayout
    /// Maximum allowed lane index.
    var lastLane = Int.max

    var body: some View {
        if let entry = session.reminder, let shown = session.reminderDrag?.shown,
            shown.minute == nil, row.days.contains(shown.day)
        {
            let column = row.start.distance(to: shown.day)
            let own = row.segments.first { $0.id == entry.id && $0.columns.contains(column) }?.lane
            ReminderChip(
                entry: ReminderEntry(entry.reminder, on: shown.day), isDone: false,
                isOverdue: false, note: nil, isRaised: true, isSelected: true)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
                .weekSlot(
                    .line(
                        own ?? min(row.freeLane(in: column...column), lastLane),
                        columns: column...column, flushLeading: false, flushTrailing: false))
                .zIndex(1)
        }
    }
}

#if os(macOS)
    /// Pointer drag modifier for moving reminders on macOS (analogous to `dragsTime`/`dragsDays`).
    private struct ReminderPointerDrag: ViewModifier {
        @Environment(AppModel.self) private var model
        @Environment(GridDragSession.self) private var session
        @GestureState private var isActive = false

        let entry: ReminderEntry
        let isInGrid: Bool

        func body(content: Content) -> some View {
            content
                .gesture(gesture, isEnabled: entry.reminder.canEdit)
                .onChange(of: isActive) { _, isActive in
                    guard !isActive else { return }
                    // Fallback cleanup when `DragGesture` cancels without firing `onEnded`.
                    let gesture = session.gestureCount
                    Task {
                        try? await Task.sleep(for: .milliseconds(100))
                        session.gestureStopped(gesture)
                    }
                }
        }

        private var gesture: some Gesture {
            DragGesture(
                minimumDistance: 4, coordinateSpace: isInGrid ? .timeGrid : .allDaySection)
                .updating($isActive) { _, isActive, _ in isActive = true }
                .onChanged {
                    session.update(
                        entry, isInGrid: isInGrid, from: $0.startLocation, to: $0.location,
                        in: model)
                }
                .onEnded { _ in session.end(in: model) }
        }
    }

    extension View {
        func dragsReminder(_ entry: ReminderEntry, isInGrid: Bool) -> some View {
            modifier(ReminderPointerDrag(entry: entry, isInGrid: isInGrid))
        }
    }
#else
    /// Touch press-and-drag modifier for moving reminders from the all-day row on iOS.
    private struct AllDayReminderTouchDrag: ViewModifier {
        @Environment(AppModel.self) private var model
        @Environment(GridDragSession.self) private var session
        @State private var start: CGPoint?
        @State private var grips = 0

        let entry: ReminderEntry
        let isEnabled: Bool

        func body(content: Content) -> some View {
            content
                .gesture(
                    TouchDrag(minimumDuration: TouchDrag.hold, space: .allDaySection) { location in
                        guard isEnabled, entry.reminder.canEdit else { return }
                        start = location
                        grips += 1
                        move(to: location)
                    } moved: {
                        move(to: $0)
                    } ended: { outcome in
                        guard start != nil else { return }
                        start = nil
                        switch outcome {
                        case .finished: session.end(in: model)
                        case .interrupted: session.gestureStopped(session.gestureCount)
                        }
                    }
                )
                .sensoryFeedback(.impact, trigger: grips)
                .sensoryFeedback(trigger: start == nil ? nil : session.reminderDrag?.target) {
                    old, new in old != nil && new != nil ? .selection : nil
                }
        }

        private func move(to location: CGPoint) {
            guard let start else { return }
            session.update(entry, isInGrid: false, from: start, to: location, in: model)
        }
    }

    extension View {
        func touchDragsReminder(_ entry: ReminderEntry, isEnabled: Bool = true) -> some View {
            modifier(AllDayReminderTouchDrag(entry: entry, isEnabled: isEnabled))
        }
    }
#endif
