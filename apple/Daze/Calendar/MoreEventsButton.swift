#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// "+3 more", and the full list of the day it opens.
    struct MoreEventsButton: View {
        @Environment(AppModel.self) private var model

        let day: Day
        let count: Int
        /// The selected event is one of those that didn't fit.
        let hidesSelection: Bool
        let occurrences: [OccurrenceView]

        var body: some View {
            Button {
                model.selectedDay = day
                model.openDayList = day
            } label: {
                Text("+\(count) more", comment: "Below a day's events when some don't fit.")
                    .font(Theme.Typeface.event)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .padding(.horizontal, Theme.Space.xs)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                    .background {
                        if hidesSelection {
                            RoundedRectangle(cornerRadius: Theme.Radius.chip)
                                .fill(.dayWash(.selected))
                        }
                    }
                    .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .popover(isPresented: isPresented, arrowEdge: .trailing) {
                DayEventsList(day: day, occurrences: occurrences)
            }
            .accessibilityLabel(
                Text("^[\(count) more event](inflect: true)", comment: "VoiceOver: events that don't fit in a day."))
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
