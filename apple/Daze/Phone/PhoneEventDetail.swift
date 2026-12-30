#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// The screen a tap on an event opens.
    struct PhoneEventDetail: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        /// Stays while the screen slides away after the event is gone.
        @State private var last: OccurrenceView?

        var body: some View {
            Group {
                if let occurrence = phone.openEvent ?? last {
                    details(of: occurrence)
                }
            }
            .onChange(of: phone.openEvent, initial: true) { _, event in
                if let event { last = event }
            }
        }

        private func details(of occurrence: OccurrenceView) -> some View {
            ScrollView {
                EventDetailReader(occurrence: occurrence) { detail, more, failure in
                    EventDetailContent(
                        occurrence: occurrence, detail: detail, more: more, failure: failure,
                        calendar: model.calendar(id: occurrence.calendarId),
                        today: model.clock.today, context: model.clock.context,
                        reply: { reply in Task { await model.reply(reply, to: occurrence) } })
                }
                .padding(Theme.Space.xl)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .navigationTitle("Event")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if occurrence.canEdit {
                    ToolbarItem(placement: .primaryAction) {
                        Button("Edit") { model.edit(occurrence) }
                    }
                    ToolbarItem(placement: .bottomBar) {
                        Button("Delete Event", role: .destructive) { model.delete(occurrence) }
                            .foregroundStyle(.red)
                    }
                }
            }
        }
    }
#endif
