#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Overflow button ("N more") opening the day's full event list popover.
    struct MoreEventsButton: View {
        @Environment(AppModel.self) private var model
        @State private var isHovered = false

        let day: Day
        let count: Int
        /// True when the currently selected event is among the hidden occurrences.
        let hidesSelection: Bool
        let occurrences: [OccurrenceView]
        var reminders: [ReminderEntry] = []
        /// Space before the text, which lines up with what the day shows above it.
        var inset = Theme.Space.s

        var body: some View {
            Button {
                model.closePopovers()
                model.selectedDay = day
                model.openDayList = day
            } label: {
                Text("\(count) more", comment: "Overflow indicator for hidden events on a day.")
                    .font(Theme.Typeface.event)
                    .fontWeight(.semibold)
                    .foregroundStyle(.dazeMuted)
                    .lineLimit(1)
                    .padding(.horizontal, inset)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                    .background {
                        Pill().fill(.dazeInk.opacity(hidesSelection || isHovered ? 0.08 : 0))
                            .animation(Theme.Motion.hover, value: isHovered)
                            .animation(Theme.Motion.hover, value: hidesSelection)
                    }
                    .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .onHover { isHovered = $0 }
            .floating(isPresented: isPresented) {
                DayEventsList(day: day, occurrences: occurrences, reminders: reminders)
            }
            .accessibilityLabel(
                reminders.isEmpty
                    ? Text("^[\(count) more event](inflect: true)", comment: "VoiceOver: count of hidden events on a day.")
                    : Text("^[\(count) more item](inflect: true)", comment: "VoiceOver: count of hidden events and reminders on a day."))
        }

        private var isPresented: Binding<Bool> {
            Binding {
                model.openDayList == day
            } set: { shown in
                if !shown, model.openDayList == day { model.openDayList = nil }
            }
        }
    }
#endif
