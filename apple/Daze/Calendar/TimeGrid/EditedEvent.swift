import DazeFFI
import SwiftUI

// Live calendar preview of the event currently open in the editor.

/// Timed preview blocks rendered inside a time grid.
struct EditedEventBlocks: View {
    let form: EventForm
    let days: Range<Day>
    let hourHeight: CGFloat
    /// Date context matching the host grid's time zone.
    let context: DateContext

    var body: some View {
        if let span = form.gridSpan(in: context) {
            let geometry = TimeGridGeometry(days: days, width: 0, hourHeight: hourHeight)
            let time = context.timeDescription(of: span)
            ForEach(span.pieces(of: "edited", in: days), id: \.day) { piece in
                EventBlock(
                    title: form.displayTitle, hex: form.hex, treatment: .normal, time: time,
                    location: form.location, isSelected: true,
                    height: geometry.blockHeight(of: piece),
                    continuesBefore: piece.continuesBefore, continuesAfter: piece.continuesAfter)
                    #if os(macOS)
                        .anchorPreference(key: EditorAnchorKey.self, value: .bounds) { $0 }
                    #endif
                    .timeGridSlot(.block(.init(alone: piece)))
            }
        }
    }
}

#if os(macOS)
    struct EditedEventPreview: View {
        @Environment(AppModel.self) private var model

        let days: Range<Day>
        let hourHeight: CGFloat

        var body: some View {
            if let form = model.editorForm {
                EditedEventBlocks(
                    form: form, days: days, hourHeight: hourHeight, context: model.clock.context)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            }
        }
    }

    /// Preview bar in the all-day section for all-day or 24h+ events.
    struct EditedBar: View {
        let title: String
        let hex: String
        let segment: WeekLayout.Segment
        let lane: Int

        /// Returns nil if the form does not produce a bar in `row`. Preserves the original lane of
        /// `own` when editing an existing bar.
        init?(_ form: EventForm, in row: WeekLayout, own: String?, lastLane: Int, context: DateContext) {
            guard let days = form.barDays(in: context),
                let segment = WeekLayout(
                    start: row.start, dayCount: row.dayCount,
                    items: [LayoutItem(id: "edited", days: days, isBar: true, startMs: 0)]
                ).segments.first
            else { return nil }
            title = form.displayTitle
            hex = form.hex
            self.segment = segment
            let before = row.segments.first { $0.id == own }?.lane
            lane = min(before ?? row.freeLane(in: segment.columns), lastLane)
        }

        var body: some View {
            EventChip(
                title: title, hex: hex, treatment: .normal, time: nil, isBar: true,
                isSelected: true, continuesBefore: segment.continuesBefore,
                continuesAfter: segment.continuesAfter)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
                .anchorPreference(key: EditorAnchorKey.self, value: .bounds) { $0 }
                .weekSlot(
                    .line(
                        lane, columns: segment.columns, flushLeading: segment.continuesBefore,
                        flushTrailing: segment.continuesAfter))
                .zIndex(1)
        }
    }
#endif
