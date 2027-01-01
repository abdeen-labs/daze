#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// Event chip wrapper used in wide month view and the iOS time-grid all-day row.
    struct PhoneEventChip: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        /// Present in the all-day row to suppress tap navigation during a drag.
        @Environment(GridDragSession.self) private var session: GridDragSession?

        let occurrence: OccurrenceView
        let segment: WeekLayout.Segment

        var body: some View {
            // Omit inline time label in narrow mobile columns.
            EventChip(
                title: occurrence.displayTitle, hex: occurrence.color,
                treatment: occurrence.treatment, time: nil, isBar: segment.isBar,
                isSelected: false, isPast: occurrence.isPast(nowMs: model.clock.now().ms),
                isBirthday: occurrence.isBirthday,
                continuesBefore: segment.continuesBefore, continuesAfter: segment.continuesAfter)
                .onTapGesture {
                    // Ignore tap if a drag gesture is active.
                    if session?.drag == nil { phone.open(occurrence) }
                }
                .phoneEventAccessibility(occurrence)
        }
    }

    struct PhoneMoreButton: View {
        @Environment(\.gridDensity) private var density

        let count: Int
        /// Leading inset that aligns the label with the items above it.
        let inset: CGFloat
        let action: () -> Void

        var body: some View {
            Button(action: action) {
                ViewThatFits(in: .horizontal) {
                    Text("+\(count) more")
                    Text(verbatim: "+\(count)")
                }
                .font(density.eventFont)
                .foregroundStyle(.dazeMuted)
                .lineLimit(1)
                .fixedSize()
                .padding(.leading, inset)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(
                Text(
                    "^[\(count) more item](inflect: true)",
                    comment: "VoiceOver: count of hidden events and reminders on a day."))
        }
    }

    /// The events and reminders behind "+N more" in the day view.
    struct PhoneMoreList: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        let more: GridContents.More

        var body: some View {
            FittingScroll(maxHeight: 420) {
                VStack(spacing: Theme.Space.xs) {
                    ForEach(
                        Agenda(
                            of: more.occurrences, on: more.day..<more.day + 1,
                            in: model.clock.context
                        ).sections.flatMap(\.rows)
                    ) {
                        AgendaEventRow(
                            row: $0, anchor: .list(day: more.day), opening: { phone.open($0) })
                    }
                    ForEach(more.reminders) { entry in
                        ReminderRow(entry: entry, anchor: .list(day: more.day)) {
                            phone.open(entry.reminder)
                        }
                    }
                }
                .padding(Theme.Space.m)
            }
            .frame(width: Theme.Agenda.width)
            .background(.dazeCard)
        }
    }

    /// Accessibility formatting helpers for day cells.
    enum PhoneDayWording {
        static func name(of day: Day, isToday: Bool, in context: DateContext) -> Text {
            let date = context.format(
                day, context.style.weekday(.wide).month(.wide).day().year())
            return isToday ? Text("Today, \(date)") : Text(date)
        }

        static func count(_ events: Int, reminders: Int = 0) -> Text {
            let events = Text(
                "^[\(events) event](inflect: true)",
                comment: "VoiceOver: number of events on a day.")
            guard reminders > 0 else { return events }
            let count = Text(
                "^[\(reminders) reminder](inflect: true)",
                comment: "VoiceOver: number of reminders on a day.")
            return Text("\(events), \(count)")
        }
    }

    extension View {
        /// Attaches combined VoiceOver label, tap action, and edit/delete actions for an iOS event view.
        func phoneEventAccessibility(_ occurrence: OccurrenceView) -> some View {
            modifier(PhoneEventAccessibility(occurrence: occurrence))
        }
    }

    private struct PhoneEventAccessibility: ViewModifier {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        let occurrence: OccurrenceView

        func body(content: Content) -> some View {
            content
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(
                    occurrence.accessibilityDescription(
                        calendarName: model.calendar(id: occurrence.calendarId)?.name,
                        in: model.clock.context))
                .accessibilityAddTraits(.isButton)
                .accessibilityAction { phone.open(occurrence) }
                .accessibilityActions {
                    if occurrence.canEdit {
                        Button("Edit") { model.edit(occurrence) }
                        if occurrence.canCopyWithoutGuests {
                            Button("Copy without guests") {
                                model.copyWithoutGuests(occurrence)
                            }
                        }
                        Button("Delete") { model.delete(occurrence) }
                    }
                }
        }
    }
#endif
