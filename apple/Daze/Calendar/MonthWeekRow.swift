#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Single week row in month view containing seven day cells, event chips, and overflow buttons.
    struct MonthWeekRow: View {
        @Environment(AppModel.self) private var model
        @Environment(\.layoutDirection) private var layoutDirection
        @State private var width: CGFloat = 0

        let week: WeekLayout
        let fitted: WeekLayout.Fitted
        let month: Range<Day>
        let metrics: WeekRowMetrics
        let showsTimes: Bool
        let occurrences: [String: OccurrenceView]
        let reminders: [String: ReminderEntry]

        var body: some View {
            let context = model.clock.context
            WeekRowLayout(
                start: week.start, metrics: metrics, lineInset: Theme.Month.gap / 2 + 4
            ) {
                ForEach(0..<7) { column in
                    let day = week.start + column
                    MonthDayCell(
                        day: day, isInMonth: month.contains(day), isToday: day == model.clock.today,
                        isSelected: day == (model.editorForm?.startDay ?? model.selectedDay),
                        eventCount: week.occurrenceIDs(on: day).count { occurrences[$0] != nil },
                        reminderCount: week.occurrenceIDs(on: day).count { reminders[$0] != nil },
                        headerHeight: metrics.header)
                        .weekSlot(.day(day))
                        .accessibilitySortPriority(priority(column: column, line: -1))
                }
                ForEach(fitted.segments) { segment in
                    if let occurrence = occurrences[segment.id] {
                        chip(occurrence, segment, context)
                            .transition(.grow)
                            .weekSlot(week.slot(of: segment))
                            .accessibilitySortPriority(
                                priority(column: segment.columns.lowerBound, line: segment.lane))
                    } else if let entry = reminders[segment.id] {
                        CalendarReminder(entry: entry, anchor: .chip(week: week.start), place: .month)
                            .opacity(isOutside(segment) ? Theme.Month.outsideOpacity : 1)
                            .transition(.grow)
                            .weekSlot(week.slot(of: segment))
                            .accessibilitySortPriority(
                                priority(column: segment.columns.lowerBound, line: segment.lane))
                    }
                }
                ForEach(week.days) { day in
                    let column = week.start.distance(to: day)
                    let count = fitted.hiddenCounts[column]
                    if count > 0 {
                        moreButton(day: day, count: count, column: column)
                    }
                }
            }
            .clipped()
            .onGeometryChange(for: CGFloat.self, of: \.size.width) { width = $0 }
            .pinchesToZoom { point in
                let x = layoutDirection == .leftToRight ? point.x : width - point.x
                return week.start + DayColumns(count: 7).index(at: x, in: width)
            }
            .motion(Theme.Motion.slide, value: month)
            .motion(model.isShowingEdit ? nil : Theme.Motion.slide, value: model.reloads)
            .motion(Theme.Motion.slide, value: model.reminders.reloads)
            .accessibilityElement(children: .contain)
            .onChange(of: model.openDetail) {
                model.openInListIfHidden(in: week, showing: fitted)
            }
            .onChange(of: model.reminders.openDetail) {
                model.openReminderInListIfHidden(in: week, showing: fitted)
            }
        }

        private func chip(
            _ occurrence: OccurrenceView, _ segment: WeekLayout.Segment, _ context: DateContext
        ) -> some View {
            let anchor = DetailPresentation.Anchor.chip(week: week.start)
            let day = week.start + segment.columns.lowerBound
            let isSelected = occurrence.id == model.selectedOccurrenceID
            let showsTime = showsTimes && occurrence.allDay == nil && !segment.continuesBefore
            return EventChip(
                title: occurrence.displayTitle, hex: occurrence.color,
                treatment: occurrence.treatment,
                time: showsTime ? context.compactTime(ms: occurrence.startMs) : nil,
                isBar: segment.isBar, isSelected: isSelected,
                isPast: occurrence.isPast(nowMs: model.clock.now().ms),
                isBirthday: occurrence.isBirthday,
                continuesBefore: segment.continuesBefore, continuesAfter: segment.continuesAfter)
                .opacity(isOutside(segment) ? Theme.Month.outsideOpacity : 1)
                .eventInteraction(
                    occurrence, on: day, anchor: anchor, isSelected: isSelected,
                    isDetailOpen: model.openDetail
                        == DetailPresentation(occurrenceID: occurrence.id, anchor: anchor))
        }

        /// True when all days covered by this segment fall outside the current month.
        private func isOutside(_ segment: WeekLayout.Segment) -> Bool {
            !segment.columns.contains { month.contains(week.start + $0) }
        }

        private func moreButton(day: Day, count: Int, column: Int) -> some View {
            let ids = week.occurrenceIDs(on: day)
            let shown = Set(fitted.segments.map(\.id))
            let hidesSelection =
                (model.selectedOccurrenceID ?? model.reminders.selectedID)
                .map { ids.contains($0) && !shown.contains($0) } ?? false
            // Placed in the reserved overflow lane; see `WeekLayout.fitted`.
            let line = (fitted.segments.filter { $0.columns.contains(column) }.map(\.lane).max() ?? -1) + 1
            return MoreEventsButton(
                day: day, count: count, hidesSelection: hidesSelection,
                occurrences: ids.compactMap { occurrences[$0] },
                reminders: ids.compactMap { reminders[$0] })
                .weekSlot(.line(line, on: day))
                .accessibilitySortPriority(priority(column: column, line: line))
        }

        /// VoiceOver sort priority: column-major (left to right), then top to bottom within each day.
        private func priority(column: Int, line: Int) -> Double {
            Double(1000 * (7 - column) - line)
        }
    }

    /// Context menu for a day.
    struct DayMenuItems: View {
        @Environment(AppModel.self) private var model

        let day: Day

        var body: some View {
            if model.viewMode != .day {
                Button("Open day") { model.openDay(day) }
                Divider()
            }
            Button("New event") { model.createEvent(on: day) }
            Button("New all-day event") { model.createEvent(on: day, allDay: true) }
            NewReminderItem(day: day)
        }
    }

    /// Background cell for a single day in month view; event chips are overlaid above it.
    private struct MonthDayCell: View {
        @Environment(AppModel.self) private var model

        let day: Day
        let isInMonth: Bool
        let isToday: Bool
        let isSelected: Bool
        let eventCount: Int
        let reminderCount: Int
        let headerHeight: CGFloat

        var body: some View {
            let shape = RoundedRectangle(cornerRadius: Theme.Radius.lane)
            shape
                .fill(isToday ? .dazeToday : .dazeLane)
                .opacity(isInMonth || isToday ? 1 : 0.5)
                .overlay {
                    shape.strokeBorder(.dazeAccent, lineWidth: 2)
                        .opacity(isSelected ? 1 : 0)
                        .animation(Theme.Motion.hover, value: isSelected)
                }
                .padding(Theme.Month.gap / 2)
                .anchorPreference(key: EditorAnchorKey.self, value: .bounds) {
                    day == model.editorForm?.startDay ? $0 : nil
                }
                .contentShape(.rect)
                .onTapGesture { model.click(day: day, count: currentClickCount) }
                .contextMenu { DayMenuItems(day: day) }
                // Expose only the day-number header to VoiceOver; making the full cell accessible
                // would occlude overlaid event chips during screen exploration.
                .accessibilityHidden(true)
                .overlay(alignment: .topLeading) { number }
        }

        /// The day number. Double-clicking it opens the day, while double-clicking the rest of the
        /// cell creates an event.
        private var number: some View {
            Text(label)
                .font(Theme.Typeface.monthDay)
                .foregroundStyle(isToday ? .dazeAccent : isInMonth ? .dazeInk : .dazeFaint)
                .lineLimit(1)
                .padding(.horizontal, 7)
                .frame(maxHeight: .infinity)
                .hoverPill()
                .onTapGesture { model.clickNumber(of: day, count: currentClickCount) }
                .contextMenu { DayMenuItems(day: day) }
                .padding(.leading, 6)
                .padding(.top, 5)
                .frame(height: headerHeight)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(accessibilityLabel)
                .accessibilityValue(count)
                .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : .isButton)
                .accessibilityAction { model.click(day: day, count: 1) }
                .accessibilityAction(named: "Open day") { model.openDay(day) }
                .accessibilityAction(named: "New event") { model.createEvent(on: day) }
        }

        private var count: Text {
            let events = Text(
                "^[\(eventCount) event](inflect: true)",
                comment: "VoiceOver: number of events on a day.")
            guard reminderCount > 0 else { return events }
            let reminders = Text(
                "^[\(reminderCount) reminder](inflect: true)",
                comment: "VoiceOver: number of reminders on a day.")
            return Text("\(events), \(reminders)")
        }

        /// Includes the abbreviated month name on the first day of each month.
        private var label: String {
            let style = model.clock.context.style
            return model.clock.context.format(
                day, day == day.firstOfMonth ? style.month(.abbreviated).day() : style.day())
        }

        private var accessibilityLabel: Text {
            let context = model.clock.context
            let date = context.format(
                day, context.style.weekday(.wide).month(.wide).day().year())
            return isToday ? Text("Today, \(date)") : Text(date)
        }
    }
#endif
