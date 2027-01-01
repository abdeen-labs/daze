import DazeFFI
import SwiftUI

// Shared time-grid components used on macOS and iOS.

/// Leading hour labels for the time grid, displaying the current time in accent color and hiding
/// any colliding hour label.
struct HourLabels: View {
    @Environment(AppModel.self) private var model
    @Environment(\.gridDensity) private var density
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
            .font(density.hourFont)
            .lineLimit(1)
            .minimumScaleFactor(0.7)
            .frame(height: line)
            .offset(y: CGFloat(minute) / 60 * hourHeight - line / 2)
    }
}

/// The day columns behind the time grid. They stay in place with their rounded tops while the hours
/// scroll over them.
struct DayLanes: View {
    @Environment(AppModel.self) private var model
    @Environment(\.gridDensity) private var density

    let days: Range<Day>
    let columns: DayColumns

    var body: some View {
        WeekRowLayout(
            start: days.lowerBound, metrics: WeekRowMetrics(header: 0, line: 0), columns: columns
        ) {
            ForEach(days) { day in
                UnevenRoundedRectangle(
                    topLeadingRadius: density.laneTop, topTrailingRadius: density.laneTop
                )
                .fill(day == model.clock.today ? .dazeToday : .dazeLane)
                .padding(.horizontal, density.gap / 2)
                .weekSlot(.day(day))
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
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
    @Environment(\.gridDensity) private var density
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
                let hasTimeLine = EventBlock.hasTimeLine(height: height, density: density)
                // Toward the middle of the grid, so a label wider than its day stays inside.
                let isInSecondHalf =
                    2 * days.lowerBound.distance(to: piece.day) >= days.count && days.count > 1
                Group {
                    if let occurrence = session.occurrence {
                        EventBlock(
                            title: occurrence.displayTitle, hex: occurrence.color,
                            treatment: occurrence.treatment, time: hasTimeLine ? time : "",
                            isSelected: true, height: height, continuesBefore: piece.continuesBefore,
                            continuesAfter: piece.continuesAfter)
                            .shadow(color: .black.opacity(0.25), radius: 4, y: 1)
                    } else {
                        NewEventBlock(title: density == .compact ? "" : time)
                    }
                }
                // Blocks with no room for the time have it below them.
                .overlay(alignment: isInSecondHalf ? .topTrailing : .topLeading) {
                    if session.occurrence == nil ? density == .compact : !hasTimeLine {
                        DragTimeLabel(time: time).offset(y: height + Theme.Space.xxs)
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
    @Environment(\.gridDensity) private var density

    let title: String

    var body: some View {
        RoundedRectangle(cornerRadius: density.blockRadius)
            .fill(.dazeAccent)
            .overlay(alignment: .topLeading) {
                Text(title)
                    .font(density.eventFont)
                    .fontWeight(.bold)
                    .monospacedDigit()
                    .fixedSize()
                    .foregroundStyle(.dazeOnAccent)
                    .padding(.horizontal, density.eventInset.width)
                    .padding(.vertical, 3)
            }
    }
}
