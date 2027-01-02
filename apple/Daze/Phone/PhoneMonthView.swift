#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// Density mode for month grid cells based on available width and height.
    private enum MonthCells {
        /// Small event titles for landscape; tapping anywhere in the cell opens the day.
        case low
        /// Full-sized interactive event chips on wide screens.
        case full

        var isSmall: Bool { self == .low }

        var metrics: WeekRowMetrics {
            switch self {
            case .low: WeekRowMetrics(header: 16, line: 13.5, spacing: 1)
            case .full:
                WeekRowMetrics(
                    header: 26, line: Theme.Month.line, spacing: Theme.Month.lineSpacing)
            }
        }
    }

    /// Continuous scrolling iOS month view: dots and the selected day's list in portrait, and
    /// event titles where there is no room for a list or plenty for titles.
    struct PhoneMonthView: View {
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.verticalSizeClass) private var height

        var body: some View {
            GeometryReader { proxy in
                let isWide = proxy.size.width >= PhonePosition.wideWidth
                VStack(spacing: 0) {
                    WeekdayNames(isWide: isWide)
                        .dynamicTypeSize(...limit)
                    if height == .compact || isWide {
                        PhoneMonth(cells: height == .compact ? .low : .full)
                            .dynamicTypeSize(...limit)
                            .onAppear { phone.monthGridShare = 1 }
                    } else {
                        GeometryReader { PhoneMonthDays(height: $0.size.height) }
                    }
                }
            }
        }

        /// Caps Dynamic Type inside fixed-height month cells; lists support larger sizes.
        private var limit: DynamicTypeSize {
            height == .compact ? .large : .xxLarge
        }
    }

    private struct WeekdayNames: View {
        @Environment(AppModel.self) private var model

        let isWide: Bool

        var body: some View {
            let calendar = model.clock.context.calendar
            let names =
                isWide
                ? calendar.shortStandaloneWeekdaySymbols
                : calendar.veryShortStandaloneWeekdaySymbols
            HStack(spacing: 0) {
                ForEach(0..<7, id: \.self) { column in
                    Text(names[(calendar.firstWeekday - 1 + column) % 7])
                        .frame(maxWidth: .infinity)
                }
            }
            .font(Theme.Typeface.text(10, .semibold, relativeTo: .caption))
            .foregroundStyle(.dazeMuted)
            .padding(.horizontal, Theme.Phone.monthMargin)
            .padding(.bottom, Theme.Space.xs)
            .accessibilityHidden(true)
        }
    }

    private struct PhoneMonth: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @ScaledMetric private var line: CGFloat
        @ScaledMetric private var header: CGFloat

        let cells: MonthCells

        init(cells: MonthCells) {
            self.cells = cells
            _line = ScaledMetric(wrappedValue: cells.metrics.line, relativeTo: .subheadline)
            _header = ScaledMetric(wrappedValue: cells.metrics.header, relativeTo: .headline)
        }

        var body: some View {
            let context = model.clock.context
            let entries = model.reminderEntries
            let items =
                model.occurrences.map { LayoutItem($0, in: context) }
                + entries.map { LayoutItem($0, in: context) }
            let occurrences = Dictionary(
                model.occurrences.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            let reminders = Dictionary(
                entries.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            let metrics = WeekRowMetrics(
                header: header, line: line, spacing: cells.metrics.spacing)
            let month = MonthScroll.month(at: phone.monthTop)
            WeekScroller(
                top: phone.monthTop, requests: phone.revealRequests, onScroll: phone.scrolled
            ) { start, height in
                PhoneWeekRow(
                    week: WeekLayout(start: start, items: items), cells: cells,
                    month: month..<month.adding(months: 1), metrics: metrics,
                    lines: metrics.lines(inHeight: height), occurrences: occurrences,
                    reminders: reminders)
                    .padding(.horizontal, Theme.Phone.monthMargin)
            }
        }
    }

    private struct PhoneWeekRow: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        let week: WeekLayout
        let cells: MonthCells
        let month: Range<Day>
        let metrics: WeekRowMetrics
        let lines: Int
        let occurrences: [String: OccurrenceView]
        let reminders: [String: ReminderEntry]

        var body: some View {
            let fitted = week.fitted(lines: lines)
            WeekRowLayout(
                start: week.start, metrics: metrics,
                lineInset: Theme.Phone.monthGap / 2 + (cells.isSmall ? 1.5 : 3)
            ) {
                ForEach(week.days) { day in
                    PhoneDayCell(
                        day: day, cells: cells, isInMonth: month.contains(day),
                        isToday: day == model.clock.today,
                        eventCount: week.occurrenceIDs(on: day).count { occurrences[$0] != nil },
                        reminderCount: week.occurrenceIDs(on: day).count { reminders[$0] != nil },
                        headerHeight: metrics.header)
                        .weekSlot(.day(day))
                }
                ForEach(fitted.segments) { segment in
                    item(segment)
                        .opacity(isOutside(segment) ? Theme.Month.outsideOpacity : 1)
                        .weekSlot(week.slot(of: segment))
                }
                ForEach(week.days) { day in
                    let hidden = fitted.hiddenCounts[week.start.distance(to: day)]
                    if hidden > 0 {
                        more(hidden, on: day)
                            .opacity(month.contains(day) ? 1 : Theme.Month.outsideOpacity)
                            .weekSlot(.line(lines - 1, on: day))
                    }
                }
            }
            .clipped()
            .motion(Theme.Motion.slide, value: month)
            .motion(Theme.Motion.slide, value: model.reloads)
            .motion(Theme.Motion.slide, value: model.reminders.reloads)
            .accessibilityElement(children: .contain)
        }

        @ViewBuilder private func item(_ segment: WeekLayout.Segment) -> some View {
            if let occurrence = occurrences[segment.id] {
                if cells.isSmall {
                    CompactEvent(occurrence: occurrence, segment: segment).isPartOfDay()
                } else {
                    PhoneEventChip(occurrence: occurrence, segment: segment)
                }
            } else if let entry = reminders[segment.id] {
                if cells.isSmall {
                    CompactReminder(reminder: entry.reminder).isPartOfDay()
                } else {
                    CalendarReminder(entry: entry, place: .month)
                }
            }
        }

        @ViewBuilder private func more(_ count: Int, on day: Day) -> some View {
            if cells.isSmall {
                Text("+\(count)", comment: "Number of events that do not fit in a day.")
                    .font(Theme.Typeface.phoneMonthEvent)
                    .fontWeight(.bold)
                    .foregroundStyle(.dazeMuted)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .isPartOfDay()
            } else {
                PhoneMoreButton(count: count, inset: Theme.Space.s) { phone.openDay(day) }
            }
        }

        private func isOutside(_ segment: WeekLayout.Segment) -> Bool {
            !segment.columns.contains { month.contains(week.start + $0) }
        }
    }

    extension View {
        /// Disables hit testing and accessibility so taps and VoiceOver target the parent day cell.
        fileprivate func isPartOfDay() -> some View {
            allowsHitTesting(false).accessibilityHidden(true)
        }
    }

    // MARK: - Cell Views

    private struct PhoneDayCell: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        let day: Day
        let cells: MonthCells
        let isInMonth: Bool
        let isToday: Bool
        let eventCount: Int
        let reminderCount: Int
        let headerHeight: CGFloat

        var body: some View {
            let context = model.clock.context
            let isSmall = cells.isSmall
            let number = context.format(
                day,
                day == day.firstOfMonth
                    ? context.style.month(.abbreviated).day() : context.style.day())
            RoundedRectangle(cornerRadius: isSmall ? Theme.Radius.cell : Theme.Radius.field)
                .fill(isToday ? .dazeToday : .dazeLane)
                .opacity(isInMonth || isToday ? 1 : 0.5)
                .padding(Theme.Phone.monthGap / 2)
                .overlay(alignment: isSmall ? .top : .topLeading) {
                    Text(number)
                        .font(Theme.Typeface.heading(isSmall ? 11 : 13, relativeTo: .headline))
                        .lineLimit(1)
                        .minimumScaleFactor(0.7)
                        .foregroundStyle(
                            isToday ? .dazeAccent : isInMonth ? .dazeInk : .dazeFaint)
                        .padding(.horizontal, isSmall ? Theme.Space.xs : 11)
                        .frame(height: headerHeight)
                }
                .contentShape(.rect)
                .onTapGesture { phone.openDay(day) }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(PhoneDayWording.name(of: day, isToday: isToday, in: context))
                .accessibilityValue(PhoneDayWording.count(eventCount, reminders: reminderCount))
                .accessibilityAddTraits(.isButton)
                .accessibilityAction { phone.openDay(day) }
                .accessibilityAction(named: "New event") { model.createEvent(on: day) }
        }
    }

    /// Compact colored event bar spanning its day columns.
    private struct CompactEvent: View {
        @Environment(AppModel.self) private var model
        @Environment(\.colorScheme) private var colorScheme
        @Environment(\.colorSchemeContrast) private var contrast

        let occurrence: OccurrenceView
        let segment: WeekLayout.Segment

        var body: some View {
            let face = EventFace(
                EventPalette(hex: occurrence.color, colorScheme, contrast),
                treatment: occurrence.treatment,
                isPast: occurrence.isPast(nowMs: model.clock.now().ms))
            let leading = segment.continuesBefore ? 0 : Theme.Phone.monthEventRadius
            let trailing = segment.continuesAfter ? 0 : Theme.Phone.monthEventRadius
            CompactTitle(title: occurrence.displayTitle) {
                Text(occurrence.displayTitle)
                    .strikethrough(occurrence.treatment == .declined)
                    .giftForBirthday(occurrence.isBirthday, size: 9)
            }
            .foregroundStyle(face.inkStyle)
            .background {
                EventFaceBackground(
                    face: face,
                    shape: UnevenRoundedRectangle(
                        topLeadingRadius: leading, bottomLeadingRadius: leading,
                        bottomTrailingRadius: trailing, topTrailingRadius: trailing))
            }
        }
    }

    private struct CompactReminder: View {
        @Environment(AppModel.self) private var model

        let reminder: ReminderView

        var body: some View {
            let isDone = model.reminders.isCompleted(reminder)
            CompactTitle(title: reminder.displayTitle) {
                HStack(spacing: Theme.Space.xxs) {
                    ReminderCheck(hex: reminder.color, isOn: isDone, size: 8)
                    Text(reminder.displayTitle).strikethrough(isDone)
                }
            }
            .foregroundStyle(isDone ? .dazeMuted : .dazeInk)
            .opacity(isDone ? Theme.Reminder.doneOpacity : 1)
        }
    }

    /// Single-line label that fades at its trailing edge instead of truncating with an ellipsis.
    private struct CompactTitle<Content: View>: View {
        let title: String
        @ViewBuilder let content: Content

        var body: some View {
            content
                .font(Theme.Typeface.phoneMonthEvent)
                .lineLimit(1)
                .fadesEnd(of: title)
                .padding(.leading, 3)
                .frame(maxHeight: .infinity)
        }
    }
#endif
