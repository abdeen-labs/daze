#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Popover listing all events on a day (opened from "+N more"), with inline expansion like the
    /// agenda.
    struct DayEventsList: View {
        @Environment(AppModel.self) private var model

        let day: Day
        let occurrences: [OccurrenceView]
        var reminders: [ReminderEntry] = []

        var body: some View {
            let context = model.clock.context
            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                Text(context.format(day, context.style.weekday(.wide).month(.wide).day()))
                    .font(Theme.Typeface.section)
                    .padding(.horizontal, Theme.Space.l)
                    .accessibilityAddTraits(.isHeader)
                FittingScroll(maxHeight: 420) {
                    VStack(spacing: 0) {
                        ForEach(
                            Agenda(of: occurrences, on: day..<day + 1, in: context).sections
                                .flatMap(\.rows)
                        ) { row in
                            AgendaEventRow(row: row, anchor: .list(day: day))
                        }
                        ForEach(reminders) { ReminderRow(entry: $0, anchor: .list(day: day)) }
                    }
                    .animatesAgenda()
                }
            }
            .padding(.horizontal, Theme.Space.s)
            .padding(.vertical, 14)
            .frame(width: Theme.Agenda.width)
            .background(.dazeCard)
        }
    }
#endif
