import DazeFFI
import SwiftUI

// What the Mac's and the iPhone's time grids draw alike.

/// What a block needs, worked out once when events load rather than with each click.
struct GridBlock: Identifiable {
    let placed: OverlapLayout.Placed
    let occurrence: OccurrenceView
    let span: WallSpan
    let time: String

    var id: String { placed.id }

    /// The timed events of some days, each piece in its place.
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

/// The hours beside the grid, with the current time in the accent. The hour it would run into is
/// left out.
struct HourLabels: View {
    @Environment(AppModel.self) private var model
    @ScaledMetric(relativeTo: .caption) private var line: CGFloat = 16

    let hourHeight: CGFloat
    /// Today is on screen.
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

/// What shows of the scrolling grid: everything, except the corners above each day.
nonisolated struct LaneTops: Shape {
    let columns: DayColumns
    let leading: CGFloat
    var trailing: CGFloat = 0

    func path(in rect: CGRect) -> Path {
        let radius = Theme.Radius.laneTop
        let margin = Theme.Grid.gap / 2
        let width = rect.width - leading - trailing
        var path = Path()
        path.addRect(CGRect(x: rect.minX, y: rect.minY, width: leading, height: rect.height))
        path.addRect(
            CGRect(x: rect.maxX - trailing, y: rect.minY, width: trailing, height: rect.height))
        path.addRect(rect.divided(atDistance: radius, from: .minYEdge).remainder)
        for column in 0..<columns.count {
            // A day that only peeks in goes on past the edge of the screen.
            let isCut = columns.peek != nil && column == columns.count - 1
            let left = columns.edge(column, in: width) + margin
            let right = columns.edge(column + 1, in: width) - (isCut ? 0 : margin)
            path.addPath(
                UnevenRoundedRectangle(
                    topLeadingRadius: radius, topTrailingRadius: isCut ? 0 : radius
                )
                .path(
                    in: CGRect(
                        x: rect.minX + leading + left, y: rect.minY, width: max(0, right - left),
                        height: radius + 1)))
        }
        return path
    }
}

/// The current time across today's column, behind its events.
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
    /// Minutes since midnight on the wall clock. `date` is a timeline's.
    func minuteOfToday(at date: Date) -> Int {
        context.wallMinutes(at: now(date)) - WallSpan.minutes(at: today, minute: 0)
    }
}

/// The event as it would be if the drag ended now, with its times.
struct TimeDragPreview: View {
    @Environment(AppModel.self) private var model
    @Environment(GridDragSession.self) private var session

    let days: Range<Day>
    let hourHeight: CGFloat

    var body: some View {
        if let drag = session.timeDrag {
            let time = model.clock.context.timeDescription(of: drag.span)
            ForEach(drag.span.pieces(of: "drag", in: days), id: \.day) { piece in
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
                            // A short block has no line for the time, so it goes below.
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

/// The same in the all-day section: the dragged event on the days it would move to, in the
/// lane it came from, or a new event in the first free one.
struct AllDayDragPreview: View {
    @Environment(GridDragSession.self) private var session

    let row: WeekLayout
    /// The last lane there is room for.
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
                        continuesBefore: shown.continuesBefore,
                        continuesAfter: shown.continuesAfter)
                        .modifier(Placed(lane: lane, segment: shown))
                }
            } else {
                NewEventBlock(title: String(localized: "New event"))
                    .modifier(
                        Placed(
                            lane: min(row.freeLane(in: shown.columns), lastLane), segment: shown))
            }
        }
    }

    private struct Placed: ViewModifier {
        let lane: Int
        let segment: WeekLayout.Segment

        func body(content: Content) -> some View {
            content
                .allowsHitTesting(false)
                .accessibilityHidden(true)
                .weekSlot(
                    .line(
                        lane, columns: segment.columns, flushLeading: segment.continuesBefore,
                        flushTrailing: segment.continuesAfter))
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

/// An event that is being made by dragging.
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
