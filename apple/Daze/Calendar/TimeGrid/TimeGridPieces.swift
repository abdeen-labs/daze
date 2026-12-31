import DazeFFI
import SwiftUI

// Shared time-grid components used on macOS and iOS.

/// Precomputed layout and display data for a timed event block.
struct GridBlock: Identifiable {
    let placed: OverlapLayout.Placed
    let occurrence: OccurrenceView
    let span: WallSpan
    let time: String

    var id: String { placed.id }

    /// Computes overlap-resolved blocks for timed occurrences within `days`.
    static func blocks(
        of occurrences: [OccurrenceView], on days: Range<Day>, hourHeight: CGFloat,
        in context: DateContext
    ) -> [GridBlock] {
        var sources: [String: (occurrence: OccurrenceView, span: WallSpan, time: String)] = [:]
        var pieces: [WallSpan.Piece] = []
        for occurrence in occurrences where !LayoutItem(occurrence, in: context).isBar {
            let span = occurrence.wallSpan(in: context)
            let own = span.pieces(of: occurrence.id, in: days)
            guard !own.isEmpty else { continue }
            pieces += own
            sources[occurrence.id] = (occurrence, span, occurrence.timeOfDay(in: context))
        }
        let minimum = TimeGridGeometry.minimumMinutes(hourHeight: hourHeight)
        return Dictionary(grouping: pieces, by: \.day)
            .sorted { $0.key < $1.key }
            .flatMap { OverlapLayout.place($0.value, minimum: minimum) }
            .compactMap { placed in
                sources[placed.piece.occurrenceID].map {
                    GridBlock(
                        placed: placed, occurrence: $0.occurrence, span: $0.span, time: $0.time)
                }
            }
    }
}

/// Leading hour labels for the time grid, displaying the current time in accent color and hiding
/// any colliding hour label.
struct HourLabels: View {
    @Environment(AppModel.self) private var model
    @ScaledMetric(relativeTo: .caption) private var line: CGFloat = 16

    let hourHeight: CGFloat
    /// Whether today is visible in the grid.
    let showsNow: Bool

    var body: some View {
        TimelineView(.everyMinute) { timeline in
            let context = model.clock.context
            let labels = context.hourLabels
            let now = showsNow ? model.clock.minuteOfToday(at: timeline.date) : nil
            ZStack(alignment: .topTrailing) {
                Color.clear
                ForEach(labels.indices, id: \.self) { index in
                    let minute = (index + 1) * 60
                    if now.map({ abs(CGFloat($0 - minute)) / 60 * hourHeight < line }) != true {
                        label(labels[index], minute: minute)
                            .foregroundStyle(.dazeMuted)
                    }
                }
                if let now {
                    label(context.timeOfDay(minute: now), minute: now)
                        .fontWeight(.bold)
                        .foregroundStyle(.dazeAccent)
                }
            }
        }
        .padding(.trailing, Theme.Grid.labelGap)
        .frame(height: hourHeight * 24)
        .accessibilityHidden(true)
    }

    private func label(_ text: String, minute: Int) -> some View {
        Text(text)
            .font(Theme.Typeface.hour)
            .lineLimit(1)
            .minimumScaleFactor(0.7)
            .frame(height: line)
            .offset(y: CGFloat(minute) / 60 * hourHeight - line / 2)
    }
}

/// Clip mask giving each day column rounded top corners while its contents scroll.
nonisolated struct LaneTops: Shape {
    let columns: DayColumns

    func path(in rect: CGRect) -> Path {
        let radius = Theme.Radius.laneTop
        let margin = Theme.Grid.gap / 2
        var path = Path()
        var body = rect.divided(atDistance: radius, from: .minYEdge).remainder
        // Extend clip height downward so an outgoing page is not clipped if the viewport expands.
        body.size.height += rect.height
        path.addRect(body)
        for column in 0..<columns.count {
            let left = columns.edge(column, in: rect.width) + margin
            let right = columns.edge(column + 1, in: rect.width) - margin
            path.addPath(
                UnevenRoundedRectangle(
                    topLeadingRadius: radius, topTrailingRadius: radius
                )
                .path(
                    in: CGRect(
                        x: rect.minX + left, y: rect.minY, width: max(0, right - left),
                        height: radius + 1)))
        }
        return path
    }
}

/// Lines across the day view on every hour, and fainter ones on every half hour.
struct HourLines: View {
    var body: some View {
        ZStack {
            Lines(minute: 0).fill(.dazeFaint.opacity(0.4))
            Lines(minute: 30).fill(.dazeFaint.opacity(0.16))
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private nonisolated struct Lines: Shape {
        /// Minutes past each hour.
        let minute: Int

        func path(in rect: CGRect) -> Path {
            var path = Path()
            for line in stride(from: minute, to: 24 * 60, by: 60) where line > 0 {
                // Whole points keep a thin line sharp.
                let y = (CGFloat(line) / (24 * 60) * rect.height).rounded()
                path.addRect(CGRect(x: rect.minX, y: rect.minY + y, width: rect.width, height: 1))
            }
            return path
        }
    }
}

/// Horizontal current-time indicator line across today's column.
struct NowLine: View {
    @Environment(AppModel.self) private var model

    let hourHeight: CGFloat

    var body: some View {
        TimelineView(.everyMinute) { timeline in
            let minute = model.clock.minuteOfToday(at: timeline.date)
            Pill()
                .fill(.dazeAccent)
                .frame(height: Theme.Grid.nowLine)
                .offset(y: CGFloat(minute) / 60 * hourHeight - Theme.Grid.nowLine / 2)
                .frame(maxHeight: .infinity, alignment: .top)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

extension SystemClock {
    /// Wall-clock minutes since midnight for `date` (from a TimelineView).
    func minuteOfToday(at date: Date) -> Int {
        context.wallMinutes(at: now(date)) - WallSpan.minutes(at: today, minute: 0)
    }
}

/// Live overlay preview of a timed event drag or creation gesture.
struct TimeDragPreview: View {
    @Environment(AppModel.self) private var model
    @Environment(GridDragSession.self) private var session

    let days: Range<Day>
    let hourHeight: CGFloat

    var body: some View {
        if let drag = session.timeDrag {
            let time = model.clock.context.timeDescription(of: drag.span)
            // Key by index rather than day so the preview animates smoothly across day boundaries.
            let pieces = Array(drag.span.pieces(of: "drag", in: days).enumerated())
            ForEach(pieces, id: \.offset) { _, piece in
                let height = TimeGridGeometry(
                    days: days, width: 0, hourHeight: hourHeight
                ).blockHeight(of: piece)
                let hasTimeLine = EventBlock.hasTimeLine(height: height)
                Group {
                    if let occurrence = session.occurrence {
                        EventBlock(
                            title: occurrence.displayTitle, hex: occurrence.color,
                            treatment: occurrence.treatment, time: hasTimeLine ? time : "",
                            isSelected: true, height: height, continuesBefore: piece.continuesBefore,
                            continuesAfter: piece.continuesAfter)
                            // Show the drag time pill below blocks too short for an inline time line.
                            .overlay(alignment: .topLeading) {
                                if !hasTimeLine { DragTimeLabel(time: time).offset(y: height + Theme.Space.xxs) }
                            }
                            .shadow(color: .black.opacity(0.25), radius: 4, y: 1)
                    } else {
                        NewEventBlock(title: time)
                    }
                }
                .timeGridSlot(.block(.init(alone: piece)))
            }
            .allowsHitTesting(false)
            .accessibilityHidden(true)
        }
    }
}

/// Live overlay preview for all-day drag/create gestures in its original lane (or first free lane
/// for new events).
struct AllDayDragPreview: View {
    @Environment(GridDragSession.self) private var session

    let row: WeekLayout
    /// Maximum allowed lane index.
    var lastLane = Int.max

    var body: some View {
        if let drag = session.dayDrag,
            let shown = WeekLayout(
                start: row.start, dayCount: row.dayCount,
                items: [LayoutItem(id: "drag", days: drag.days, isBar: true, startMs: 0)]
            ).segments.first
        {
            if let occurrence = session.occurrence {
                if let lane = row.segments.first(where: { $0.id == occurrence.id })?.lane {
                    EventChip(
                        title: occurrence.displayTitle, hex: occurrence.color,
                        treatment: occurrence.treatment, time: nil, isBar: true, isSelected: true,
                        isBirthday: occurrence.isBirthday, continuesBefore: shown.continuesBefore,
                        continuesAfter: shown.continuesAfter)
                        .modifier(Placed(row: row, lane: lane, segment: shown))
                }
            } else {
                NewEventBlock(title: String(localized: "New event"))
                    .modifier(
                        Placed(
                            row: row, lane: min(row.freeLane(in: shown.columns), lastLane),
                            segment: shown))
            }
        }
    }

    private struct Placed: ViewModifier {
        let row: WeekLayout
        let lane: Int
        let segment: WeekLayout.Segment

        func body(content: Content) -> some View {
            content
                .allowsHitTesting(false)
                .accessibilityHidden(true)
                .weekSlot(row.slot(of: segment, lane: lane))
                .zIndex(1)
        }
    }
}

private struct DragTimeLabel: View {
    let time: String

    var body: some View {
        Text(time)
            .font(Theme.Typeface.event)
            .monospacedDigit()
            .fixedSize()
            .padding(.horizontal, Theme.Space.s)
            .padding(.vertical, Theme.Space.xxs)
            .background(.dazeCard, in: Pill())
    }
}

/// Placeholder block rendered while drag-creating a new event.
private struct NewEventBlock: View {
    let title: String

    var body: some View {
        RoundedRectangle(cornerRadius: Theme.Radius.block)
            .fill(.dazeAccent)
            .overlay(alignment: .topLeading) {
                Text(title)
                    .font(Theme.Typeface.event)
                    .fontWeight(.bold)
                    .monospacedDigit()
                    .fixedSize()
                    .foregroundStyle(.dazeOnAccent)
                    .padding(.horizontal, Theme.Event.inset.width)
                    .padding(.vertical, 3)
            }
    }
}
