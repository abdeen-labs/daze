#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// iOS chronological agenda list. It loads more days by itself near either end.
    struct PhoneAgendaView: View {
        /// Ends of the loaded days that are close to the screen.
        private struct NearEnds: Equatable {
            var start = false
            var end = false
        }

        private struct LoadTrigger: Equatable {
            let ends: NearEnds
            let isMoving: Bool
            let reloads: Int
        }

        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.verticalSizeClass) private var height
        @State private var position = ScrollPosition(idType: Day.self)
        @State private var nearEnds = NearEnds()
        @State private var isMoving = false
        /// Whether the list has moved since it was last sent to a day.
        @State private var wasScrolled = false

        var body: some View {
            let context = model.clock.context
            let reminders = Set(model.reminderEntries.map(\.day))
            let agenda = Agenda(
                of: model.occurrences, on: phone.agendaDays,
                always: reminders.union([phone.agendaAnchor, model.clock.today]), in: context)
            let firstOfMonths = Set(
                Dictionary(grouping: agenda.sections.map(\.day), by: \.firstOfMonth)
                    .values.compactMap(\.first))
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(agenda.sections) { section in
                        PhoneAgendaSection(
                            section: section, isFirstOfMonth: firstOfMonths.contains(section.day),
                            hasReminders: reminders.contains(section.day))
                            .id(section.day)
                    }
                }
                .scrollTargetLayout()
                .padding(.horizontal, 10)
                .padding(.bottom, Theme.Space.xl)
            }
            .gesture(SidewaysSwipe())
            .scrollPosition($position, anchor: .top)
            .onScrollTargetVisibilityChange(idType: Day.self, threshold: 0.01) { days in
                guard wasScrolled, let first = days.min(), let last = days.max()
                else { return }
                phone.listed(first...last)
            }
            .onScrollPhaseChange { _, phase in
                isMoving = phase != .idle
                if isMoving { wasScrolled = true }
            }
            .onScrollGeometryChange(for: NearEnds.self) { geometry in
                let screen = geometry.containerSize.height
                let top = geometry.contentOffset.y
                return NearEnds(
                    start: top < 2 * screen, end: geometry.contentSize.height - top < 3 * screen)
            } action: { _, new in
                nearEnds = new
            }
            .onChange(
                of: LoadTrigger(ends: nearEnds, isMoving: isMoving, reloads: model.reloads)
            ) {
                // Before the first load there is nothing to be near the end of.
                guard model.reloads > 0 else { return }
                if nearEnds.end { phone.showLaterEvents() }
                // Days added above would stop a moving list.
                if nearEnds.start, !isMoving { phone.showEarlierEvents() }
            }
            // The dock fades the bottom, except on a phone on its side.
            .fadesScrollEdges(height == .compact ? .all : .top)
            .onChange(of: phone.revealRequests, initial: true, showAnchor)
            // Keep the day in place while events load around it.
            .onChange(of: model.reloads + model.reminders.reloads) {
                if !wasScrolled { showAnchor() }
            }
        }

        private func showAnchor() {
            wasScrolled = false
            position.scrollTo(id: phone.agendaAnchor, anchor: .top)
        }
    }

    /// One day's heading, events, and reminders.
    private struct PhoneAgendaSection: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        let section: Agenda.Section
        /// Whether this is the month's first listed day, which names the month.
        let isFirstOfMonth: Bool
        let hasReminders: Bool

        var body: some View {
            let context = model.clock.context
            let isToday = section.day == model.clock.today
            VStack(alignment: .leading, spacing: 0) {
                Text(context.heading(of: section.day, namingMonth: isFirstOfMonth))
                    .font(Theme.Typeface.heading(17, relativeTo: .title3))
                    .foregroundStyle(isToday ? .dazeAccent : .dazeInk)
                    .accessibilityLabel(
                        PhoneDayWording.name(of: section.day, isToday: isToday, in: context))
                    .accessibilityAddTraits(.isHeader)
                    .padding(.horizontal, Theme.Agenda.margin)
                    .padding(.top, 14)
                    .padding(.bottom, Theme.Space.s)
                if !section.rows.isEmpty {
                    AgendaDay(section: section, anchor: .list(day: section.day)) { phone.open($0) }
                } else if !hasReminders {
                    Text("No events")
                        .foregroundStyle(.dazeMuted)
                        .padding(.horizontal, Theme.Agenda.margin)
                        .frame(minHeight: Theme.Agenda.row)
                }
                AgendaReminders(day: section.day, anchor: .list(day: section.day)) {
                    phone.open($0)
                }
            }
        }
    }
#endif
