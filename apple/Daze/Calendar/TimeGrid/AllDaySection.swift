#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// All-day and multi-day events above the time grid. It grows to a few lanes and then
    /// collects the rest behind "+N more".
    struct AllDaySection: View {
        @Environment(AppModel.self) private var model
        @ScaledMetric(relativeTo: .subheadline) private var line = Theme.Month.line

        private static let mostLines = 4

        let row: WeekLayout
        let occurrences: [String: OccurrenceView]

        var body: some View {
            let lines = min(max(row.laneCount, 1), Self.mostLines)
            let fitted = row.fitted(lines: lines)
            let metrics = WeekRowMetrics(
                header: Theme.Space.xs, line: line, spacing: Theme.Month.lineSpacing)
            WeekRowLayout(metrics: metrics, dayCount: row.dayCount) {
                ForEach(0..<row.dayCount, id: \.self) { column in
                    AllDayCell(day: row.start + column, isFirst: column == 0)
                        .weekSlot(.day(column))
                }
                ForEach(fitted.segments) { segment in
                    if let occurrence = occurrences[segment.id] {
                        AllDayChip(row: row.start, segment: segment, occurrence: occurrence)
                            .weekSlot(segment.slot)
                    }
                }
                ForEach(row.days) { day in
                    let column = row.start.distance(to: day)
                    if fitted.hiddenCounts[column] > 0 {
                        moreButton(day: day, count: fitted.hiddenCounts[column], fitted: fitted)
                            .weekSlot(
                                .line(
                                    lines - 1, columns: column...column, flushLeading: false,
                                    flushTrailing: false))
                    }
                }
                AllDayDragPreview(row: row)
            }
            .frame(height: metrics.header + CGFloat(lines) * (metrics.line + metrics.spacing) + Theme.Space.xxs)
            .clipped()
            .coordinateSpace(.allDaySection)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("All-Day Events")
            .onChange(of: model.openDetail) {
                model.openInListIfHidden(in: row, showing: fitted)
            }
        }

        private func moreButton(day: Day, count: Int, fitted: WeekLayout.Fitted) -> some View {
            let ids = row.occurrenceIDs(on: day)
            let hidesSelection =
                model.selectedOccurrenceID.map { id in
                    ids.contains(id) && !fitted.segments.contains { $0.id == id }
                } ?? false
            return MoreEventsButton(
                day: day, count: count, hidesSelection: hidesSelection,
                occurrences: ids.compactMap { occurrences[$0] })
        }
    }

    private struct AllDayCell: View {
        @Environment(AppModel.self) private var model

        let day: Day
        let isFirst: Bool

        var body: some View {
            GridDayBackground(day: day, isFirst: isFirst)
                .contentShape(.rect)
                .onTapGesture { model.click(day: day, count: currentClickCount) }
                .contextMenu {
                    Button("New All-Day Event") { model.createEvent(on: day, allDay: true) }
                }
                .accessibilityHidden(true)
        }
    }

    private struct AllDayChip: View {
        @Environment(AppModel.self) private var model
        @Environment(GridDragSession.self) private var session

        let row: Day
        let segment: WeekLayout.Segment
        let occurrence: OccurrenceView

        var body: some View {
            let anchor = DetailPresentation.Anchor.chip(week: row)
            let isDragged = occurrence.id == session.occurrence?.id
            let isSelected = occurrence.id == model.selectedOccurrenceID
            let showsTime = occurrence.allDay == nil && !segment.continuesBefore
            EventChip(
                title: occurrence.displayTitle, hex: occurrence.color,
                treatment: occurrence.treatment,
                time: showsTime ? model.clock.context.compactTime(ms: occurrence.startMs) : nil,
                isBar: true, isSelected: isSelected && !isDragged,
                continuesBefore: segment.continuesBefore,
                continuesAfter: segment.continuesAfter)
                .opacity(isDragged ? Theme.Event.draggedOpacity : 1)
                .dragsDays(of: occurrence)
                .eventInteraction(
                    occurrence, on: row + segment.columns.lowerBound, anchor: anchor,
                    isSelected: isSelected,
                    isDetailOpen: model.openDetail
                        == DetailPresentation(occurrenceID: occurrence.id, anchor: anchor))
        }
    }
#endif
