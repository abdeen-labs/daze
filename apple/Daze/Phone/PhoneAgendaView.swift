#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// iOS chronological agenda list with inline event expansion and incremental earlier/later loading.
    struct PhoneAgendaView: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @State private var position = ScrollPosition()
        /// Tracks whether the initial scroll to the anchor day has completed.
        @State private var isInPlace = false

        var body: some View {
            let context = model.clock.context
            let first = phone.position.day
            let reminders = Set(model.reminderEntries.map(\.day))
            let agenda = Agenda(
                of: model.occurrences, on: phone.agendaDays,
                always: reminders.union([first, model.clock.today]), in: context)
            let startsAtTitle = phone.agendaDays.lowerBound == first
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    Button("Earlier events") { phone.showEarlierEvents() }
                        .buttonStyle(.dazeSmall)
                        .padding(.leading, Theme.Agenda.margin)
                        .padding(.bottom, Theme.Space.m)
                    ForEach(agenda.sections) { section in
                        VStack(alignment: .leading, spacing: 0) {
                            if section.day != first || !startsAtTitle {
                                Text(context.name(of: section.day, near: first))
                                    .font(Theme.Typeface.heading(17, relativeTo: .title3))
                                    .accessibilityAddTraits(.isHeader)
                                    .padding(.horizontal, Theme.Agenda.margin)
                                    .padding(.top, 14)
                                    .padding(.bottom, Theme.Space.s)
                            }
                            if section.rows.isEmpty {
                                if !reminders.contains(section.day) {
                                    Text("No events")
                                        .foregroundStyle(.dazeMuted)
                                        .padding(.horizontal, Theme.Agenda.margin)
                                        .frame(minHeight: Theme.Agenda.row)
                                }
                            } else {
                                AgendaDay(section: section, anchor: .list(day: section.day))
                            }
                            AgendaReminders(day: section.day, anchor: .list(day: section.day))
                        }
                        .id(section.day)
                    }
                    Button("Later events") { phone.showLaterEvents() }
                        .buttonStyle(.dazeSmall)
                        .padding(.leading, Theme.Agenda.margin)
                        .padding(.vertical, Theme.Space.xl)
                }
                .scrollTargetLayout()
                .animatesAgenda(animatesReloads: false)
                .padding(.horizontal, 10)
            }
            .gesture(SidewaysSwipe())
            .scrollPosition($position, anchor: .top)
            // Scroll past the "Earlier events" button to start at the anchor day once loaded.
            .task(id: model.occurrences.isEmpty) {
                guard !isInPlace, !model.occurrences.isEmpty else { return }
                isInPlace = true
                position.scrollTo(id: first, anchor: .top)
            }
            .onChange(of: phone.revealRequests) { position.scrollTo(id: phone.position.day, anchor: .top) }
        }
    }
#endif
