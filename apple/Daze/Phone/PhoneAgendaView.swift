#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// Events day by day, from the chosen day on.
    struct PhoneAgendaView: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @State private var position = ScrollPosition()

        var body: some View {
            let context = model.clock.context
            let agenda = Agenda(
                of: model.occurrences, on: phone.agendaDays,
                always: [phone.position.day, model.clock.today], in: context)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0, pinnedViews: .sectionHeaders) {
                    Button("Show Earlier Events", action: showEarlier)
                        .frame(maxWidth: .infinity, minHeight: 44)
                    ForEach(agenda.sections) { section in
                        Section {
                            PhoneDayRows(rows: section.rows)
                        } header: {
                            AgendaHeader(day: section.day)
                        }
                    }
                    Button("Show Later Events") { phone.showLaterEvents() }
                        .frame(maxWidth: .infinity, minHeight: 44)
                }
            }
            .gesture(SidewaysSwipe())
            .scrollPosition($position)
            .onChange(of: phone.revealRequests) { position.scrollTo(edge: .top) }
        }

        private func showEarlier() {
            phone.showEarlierEvents()
        }
    }

    /// The events of one day, or that there are none.
    struct PhoneDayRows: View {
        let rows: [Agenda.Row]

        var body: some View {
            if rows.isEmpty {
                Text("No events")
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, Theme.Space.xl)
                    .padding(.vertical, Theme.Space.l)
            } else {
                ForEach(rows) { row in
                    PhoneEventRow(row: row)
                        .padding(.horizontal, Theme.Space.xl)
                        .overlay(alignment: .bottom) {
                            if row.id != rows.last?.id {
                                Divider().padding(.leading, 2 * Theme.Space.xl + Theme.Space.m)
                            }
                        }
                }
            }
        }
    }

    private struct AgendaHeader: View {
        @Environment(AppModel.self) private var model

        let day: Day

        var body: some View {
            let isToday = day == model.clock.today
            PhoneDayTitle(day: day)
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(isToday ? AnyShapeStyle(.dazeAccentInk) : AnyShapeStyle(.secondary))
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, Theme.Space.xl)
                .padding(.vertical, Theme.Space.s)
                .background(.background)
                .overlay(alignment: .bottom) { Divider() }
        }
    }

    /// A day in words, as a heading: "Today, Wednesday, January 13", with the year when it
    /// isn't this one.
    struct PhoneDayTitle: View {
        @Environment(AppModel.self) private var model

        let day: Day

        var body: some View {
            let context = model.clock.context
            let today = model.clock.today
            let style = context.style.weekday(.wide).month(.wide).day()
            let isThisYear = day.components.year == today.components.year
            let date = context.format(day, isThisYear ? style : style.year())
            Group {
                if day == today {
                    Text("Today, \(date)")
                } else if day == today + 1 {
                    Text("Tomorrow, \(date)")
                } else {
                    Text(date)
                }
            }
            .accessibilityAddTraits(.isHeader)
        }
    }
#endif
