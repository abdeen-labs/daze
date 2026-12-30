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

struct HourLabels: View {
    @Environment(AppModel.self) private var model

    let hourHeight: CGFloat

    var body: some View {
        let labels = model.clock.context.hourLabels
        ZStack(alignment: .topTrailing) {
            Color.clear
            ForEach(labels.indices, id: \.self) { index in
                Text(labels[index])
                    .font(Theme.Typeface.hour)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
                    .frame(height: 16)
                    .offset(y: CGFloat(index + 1) * hourHeight - 8)
            }
        }
        .padding(.trailing, Theme.Space.m)
        .frame(height: hourHeight * 24)
        .accessibilityHidden(true)
    }
}

nonisolated struct HourLines: Shape {
    let hourHeight: CGFloat

    func path(in rect: CGRect) -> Path {
        var path = Path()
        for hour in 1..<24 {
            path.addRect(
                CGRect(x: rect.minX, y: CGFloat(hour) * hourHeight, width: rect.width,
                    height: Theme.Space.hairline))
        }
        return path
    }
}

/// The current time across today's column.
struct NowLine: View {
    @Environment(AppModel.self) private var model

    let hourHeight: CGFloat

    var body: some View {
        TimelineView(.everyMinute) { timeline in
            let clock = model.clock
            let minute =
                clock.context.wallMinutes(at: clock.now(timeline.date))
                - WallSpan.minutes(at: clock.today, minute: 0)
            Rectangle()
                .fill(.dazeAccentInk)
                .frame(height: Theme.Grid.nowLine)
                .overlay(alignment: .leading) {
                    Circle()
                        .fill(.dazeAccentInk)
                        .frame(width: Theme.Grid.nowDot, height: Theme.Grid.nowDot)
                        .offset(x: -Theme.Grid.nowDot / 2)
                }
                .offset(y: (CGFloat(minute) / 60 * hourHeight) - Theme.Grid.nowLine / 2)
                .frame(maxHeight: .infinity, alignment: .top)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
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
                        NewEventBlock(time: time)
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
                NewEventBlock(time: String(localized: "New Event"))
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
            .background(.regularMaterial, in: .rect(cornerRadius: Theme.Radius.chip))
    }
}

private struct NewEventBlock: View {
    let time: String

    var body: some View {
        RoundedRectangle(cornerRadius: Theme.Radius.block)
            .fill(.dazeAccentInk.opacity(0.2))
            .strokeBorder(.dazeAccentInk)
            .overlay(alignment: .topLeading) {
                Text(time)
                    .font(Theme.Typeface.event)
                    .fontWeight(.medium)
                    .monospacedDigit()
                    .fixedSize()
                    .padding(.horizontal, Theme.Space.s)
                    .padding(.vertical, Theme.Space.xxs)
            }
            .padding(Theme.Event.blockInset)
    }
}
