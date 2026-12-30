#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// The month: a header of weekday names over one row per week.
    struct MonthView: View {
        @Environment(AppModel.self) private var model

        var body: some View {
            let context = model.clock.context
            let grid = MonthGrid(containing: model.focusedDay, in: context)
            let reminders = model.reminderEntries
            let items =
                model.occurrences.map { LayoutItem($0, in: context) }
                + reminders.map { LayoutItem($0, in: context) }
            VStack(spacing: 0) {
                WeekdayHeader(context: context)
                MonthWeeks(
                    grid: grid,
                    weeks: grid.weekStarts.map { WeekLayout(start: $0, items: items) },
                    occurrences: Dictionary(
                        model.occurrences.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first }),
                    reminders: Dictionary(
                        reminders.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first }))
            }
            .calendarKeyboard { direction in
                switch direction {
                case .left: model.moveSelectedDay(by: -1)
                case .right: model.moveSelectedDay(by: 1)
                case .up: model.moveSelectedDay(by: -7)
                case .down: model.moveSelectedDay(by: 7)
                }
            }
        }
    }

    private struct WeekdayHeader: View {
        let context: DateContext

        var body: some View {
            HStack(spacing: 0) {
                ForEach(weekdays, id: \.self) { weekday in
                    Text(context.calendar.shortStandaloneWeekdaySymbols[weekday - 1])
                        .font(Theme.Typeface.weekday)
                        .foregroundStyle(.dazeMuted)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.leading, 13)
                        .accessibilityLabel(
                            context.calendar.standaloneWeekdaySymbols[weekday - 1])
                }
            }
            .frame(height: Theme.Grid.headerHeight)
            // Each day cell reads its own weekday, so these would only repeat it.
            .accessibilityHidden(true)
        }

        /// 1 (Sunday) to 7, from the first day of the week.
        private var weekdays: [Int] {
            (0..<7).map { (context.calendar.firstWeekday - 1 + $0) % 7 + 1 }
        }
    }

    private struct MonthWeeks: View {
        // Follow the system's text size.
        @ScaledMetric(relativeTo: .subheadline) private var line = Theme.Month.line
        @ScaledMetric(relativeTo: .body) private var header = Theme.Month.headerHeight
        /// How many lines each day has room for. It changes only when a whole line more or
        /// less fits, so most of a resize doesn't rebuild anything.
        @State private var lines = 4
        /// Narrow columns leave the start times out, so that titles stay readable.
        @State private var showsTimes = true

        let grid: MonthGrid
        let weeks: [WeekLayout]
        let occurrences: [String: OccurrenceView]
        let reminders: [String: ReminderEntry]

        var body: some View {
            let metrics = WeekRowMetrics(
                header: header, line: line, spacing: Theme.Month.lineSpacing)
            let count = CGFloat(weeks.count)
            VStack(spacing: 0) {
                ForEach(weeks, id: \.start) { week in
                    MonthWeekRow(
                        week: week, fitted: week.fitted(lines: lines), month: grid.month,
                        metrics: metrics, showsTimes: showsTimes, occurrences: occurrences,
                        reminders: reminders)
                }
            }
            .onGeometryChange(for: Int.self) { proxy in
                metrics.lines(inHeight: proxy.size.height / count)
            } action: {
                lines = $0
            }
            .onGeometryChange(for: Bool.self) { [line] proxy in
                proxy.size.width / 7 >= line * 6.8
            } action: {
                showsTimes = $0
            }
        }
    }

    #if DEBUG
        #Preview("Month") {
            MonthView()
                .sampleModel()
                .frame(width: 900, height: 640)
        }
    #endif
#endif
