#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// iOS chronological agenda list that expands items in place and automatically loads additional
    /// days near either scroll boundary.
    struct PhoneAgendaView: View {
        /// Tracks whether the viewport is near the leading or trailing edge of loaded days.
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
        /// True once the user has scrolled away from the last programmatic anchor day.
        @State private var wasScrolled = false
        /// Last expanded row scrolled into view, preventing repeated scrolls when passing back
        /// over it.
        @State private var revealedRow: OpenRow?

        var body: some View {
            let context = model.clock.context
            let reminders = Set(model.reminderEntries.map(\.day))
            let agenda = Agenda(
                of: model.occurrences, on: phone.agendaDays,
                always: reminders.union([phone.agendaAnchor, model.clock.today]), in: context)
            let firstOfMonths = Set(
                Dictionary(grouping: agenda.sections.map(\.day), by: \.firstOfMonth)
                    .values.compactMap(\.first))
            ScrollViewReader { proxy in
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
                    .animatesAgenda(animatesReloads: false)
                    .padding(.horizontal, 10)
                    .padding(.bottom, Theme.Space.xl)
                }
                .onOpenRow { row in
                    guard row != revealedRow else { return }
                    revealedRow = row
                    // Prevent subsequent reloads from scrolling back to the anchor day.
                    wasScrolled = true
                    Theme.Motion.run(Theme.Motion.slide) { proxy.scrollTo(row.id) }
                }
            }
            .onChange(of: model.openDetail == nil && model.reminders.openDetail == nil) { _, isClosed in
                if isClosed { revealedRow = nil }
            }
            .onDisappear {
                model.openDetail = nil
                model.reminders.openDetail = nil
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
                // Skip boundary pagination before the initial event load completes.
                guard model.reloads > 0 else { return }
                if nearEnds.end { phone.showLaterEvents() }
                // Defer prepending earlier days until scrolling stops to avoid interrupting momentum.
                if nearEnds.start, !isMoving { phone.showEarlierEvents() }
            }
            // In compact vertical height (landscape), the dock moves to the header, so fade both
            // edges.
            .fadesScrollEdges(height == .compact ? .all : .top)
            .onChange(of: phone.revealRequests, initial: true, showAnchor)
            // Keep the anchor day pinned at the top while surrounding events finish loading.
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
        /// True for the first displayed day of a month, which includes the month name in its
        /// heading.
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
                AgendaReminders(day: section.day, anchor: .list(day: section.day))
            }
        }
    }
#endif
