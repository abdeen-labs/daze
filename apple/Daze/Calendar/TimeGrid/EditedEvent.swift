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
            // By order rather than day, so the preview moves from one day to the next.
            let pieces = Array(span.pieces(of: "edited", in: days).enumerated())
            ForEach(pieces, id: \.offset) { _, piece in
                EventBlock(
                    title: form.displayTitle, hex: form.hex, treatment: .normal, time: time,
                    location: form.location, isSelected: true,
                    height: geometry.blockHeight(of: piece),
                    continuesBefore: piece.continuesBefore, continuesAfter: piece.continuesAfter)
                    #if os(macOS)
                        .anchorPreference(key: EditorAnchorKey.self, value: .bounds) { $0 }
                    #endif
                    .motion(Theme.Motion.slide, value: span)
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
        let isBirthday: Bool
        let segment: WeekLayout.Segment
        let lane: Int
        let slot: WeekRowLayout.Slot

        /// Returns nil if the form does not produce a bar in `row`. Preserves the original lane of
        /// `own` when editing an existing bar.
        init?(
            _ form: EventForm, in row: WeekLayout, own: OccurrenceView?, lastLane: Int,
            context: DateContext
        ) {
            guard let days = form.barDays(in: context),
                let segment = WeekLayout(
                    start: row.start, dayCount: row.dayCount,
                    items: [LayoutItem(id: "edited", days: days, isBar: true, startMs: 0)]
                ).segments.first
            else { return nil }
            title = form.displayTitle
            hex = form.hex
            isBirthday = own?.isBirthday == true
            self.segment = segment
            let before = row.segments.first { $0.id == own?.id }?.lane
            lane = min(before ?? row.freeLane(in: segment.columns), lastLane)
            slot = row.slot(of: segment, lane: lane)
        }

        var body: some View {
            EventChip(
                title: title, hex: hex, treatment: .normal, time: nil, isBar: true,
                isSelected: true, isBirthday: isBirthday, continuesBefore: segment.continuesBefore,
                continuesAfter: segment.continuesAfter)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
                .anchorPreference(key: EditorAnchorKey.self, value: .bounds) { $0 }
                .motion(Theme.Motion.slide, value: slot)
                .weekSlot(slot)
                .zIndex(1)
        }
    }
#endif
