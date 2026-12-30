#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// All-day and multi-day event strip above the time grid, capping at `mostLines` lanes with
    /// "+N more" overflow.
    struct AllDaySection: View {
        @Environment(AppModel.self) private var model
        @ScaledMetric(relativeTo: .subheadline) private var line = Theme.Grid.bar

        private static let mostLines = 4

        let row: WeekLayout
        let columns: DayColumns
        let occurrences: [String: OccurrenceView]

        var body: some View {
            let edited = model.editorForm.flatMap {
                EditedBar(
                    $0, in: row, own: model.editedOccurrenceID, lastLane: Self.mostLines - 1,
                    context: model.clock.context)
            }
            let lines = max(min(row.laneCount, Self.mostLines), edited.map { $0.lane + 1 } ?? 0)
            let fitted = row.fitted(lines: lines)
            let metrics = WeekRowMetrics(
                header: Theme.Space.xxs, line: line, spacing: Theme.Grid.barSpacing)
            WeekRowLayout(metrics: metrics, columns: columns) {
                ForEach(0..<row.dayCount, id: \.self) { column in
                    AllDayCell(day: row.start + column)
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
                edited
            }
            // Preserve a minimal hit target when empty so users can create all-day events.
            .frame(height: metrics.header + CGFloat(lines) * (metrics.line + metrics.spacing) + Theme.Space.xs)
            .clipped()
            .coordinateSpace(.allDaySection)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("All-day events")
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

        var body: some View {
            Color.clear
                .contentShape(.rect)
                .onTapGesture { model.click(day: day, count: currentClickCount) }
                .contextMenu {
                    Button("New all-day event") { model.createEvent(on: day, allDay: true) }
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
            let isDragged =
                occurrence.id == session.occurrence?.id || occurrence.id == model.editedOccurrenceID
            let isSelected = occurrence.id == model.selectedOccurrenceID
            let showsTime = occurrence.allDay == nil && !segment.continuesBefore
            EventChip(
                title: occurrence.displayTitle, hex: occurrence.color,
                treatment: occurrence.treatment,
                time: showsTime ? model.clock.context.compactTime(ms: occurrence.startMs) : nil,
                isBar: true, isSelected: isSelected && !isDragged,
                isPast: occurrence.isPast(nowMs: model.clock.now().ms),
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
