#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Continuous scrolling month view with a weekday header over per-week rows.
    struct MonthView: View {
        // Scale row metrics with Dynamic Type.
        @ScaledMetric(relativeTo: .subheadline) private var line = Theme.Month.line
        @ScaledMetric(relativeTo: .body) private var header = Theme.Month.headerHeight
        @Environment(AppModel.self) private var model
        /// Hides event start times in narrow columns to keep titles readable.
        @State private var showsTimes = true

        /// Passed in so the view stays on its month while it leaves for another view.
        let top: Day
        let month: Range<Day>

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
                header: header, line: line, spacing: Theme.Month.lineSpacing)
            VStack(spacing: 0) {
                WeekdayHeader(context: context)
                WeekScroller(
                    top: top, requests: model.todayRequests,
                    onScroll: model.scrollMonth
                ) { start, height in
                    let week = WeekLayout(start: start, items: items)
                    MonthWeekRow(
                        week: week, fitted: week.fitted(lines: metrics.lines(inHeight: height)),
                        month: month, metrics: metrics, showsTimes: showsTimes,
                        occurrences: occurrences, reminders: reminders)
                }
                // Disable scrolling while the inline event editor is anchored to an event.
                .scrollDisabled(model.editorForm != nil)
                .onGeometryChange(for: Bool.self) { [line] proxy in
                    proxy.size.width / 7 >= line * 6.8
                } action: {
                    showsTimes = $0
                }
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

    #if DEBUG
        #Preview("Month") {
            CalendarContentView()
                .sampleModel()
                .frame(width: 900, height: 640)
        }
    #endif
#endif
