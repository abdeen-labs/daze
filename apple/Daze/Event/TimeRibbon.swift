import DazeFFI
import SwiftUI

/// Horizontal time-range scale and drag math (in minutes since midnight) for `TimeRibbon`.
nonisolated struct RibbonScale: Equatable, Sendable {
    enum Part: Equatable, Sendable { case start, end, whole }

    static let usual = 8 * 60..<21 * 60
    static let step = 15

    let minutes: Range<Int>

    /// Covers `usual` hours, expanding by at least one hour past an event outside that range.
    init(showing event: Range<Int>) {
        var (first, last) = (Self.usual.lowerBound, Self.usual.upperBound)
        if event.lowerBound < first { first = max(0, event.lowerBound / 60 * 60 - 60) }
        if event.upperBound > last { last = min(1440, (event.upperBound + 59) / 60 * 60 + 60) }
        minutes = first..<last
    }

    func x(_ minute: Int, width: CGFloat) -> CGFloat {
        CGFloat(minute - minutes.lowerBound) / CGFloat(minutes.count) * width
    }

    func minute(x: CGFloat, width: CGFloat) -> Int {
        guard width > 0 else { return minutes.lowerBound }
        return minutes.lowerBound + Int((x / width * CGFloat(minutes.count)).rounded())
    }

    /// Hit-tests `x` against the event's start/end handles or body (returns nil outside); short
    /// events reserve the middle third for dragging.
    func part(at x: CGFloat, of event: Range<Int>, width: CGFloat, reach: CGFloat) -> Part? {
        let (left, right) = (self.x(event.lowerBound, width: width), self.x(event.upperBound, width: width))
        guard x > left - reach, x < right + reach else { return nil }
        let inside = min(reach, (right - left) / 3)
        if x < left + inside { return .start }
        if x > right - inside { return .end }
        return .whole
    }

    /// Computes the 15-minute-snapped event range after dragging `part` by `offset` minutes.
    func dragging(_ part: Part, of event: Range<Int>, by offset: Int) -> Range<Int> {
        func snapped(_ minute: Int) -> Int {
            Int((Double(minute) / Double(Self.step)).rounded()) * Self.step
        }
        switch part {
        case .start:
            let start = min(
                max(snapped(event.lowerBound + offset), minutes.lowerBound),
                event.upperBound - Self.step)
            return max(0, start)..<event.upperBound
        case .end:
            let end = max(min(snapped(event.upperBound + offset), minutes.upperBound), event.lowerBound + Self.step)
            return event.lowerBound..<end
        case .whole:
            let last = max(minutes.lowerBound, minutes.upperBound - event.count)
            let start = min(max(snapped(event.lowerBound + offset), minutes.lowerBound), last)
            return start..<start + event.count
        }
    }

    /// Hour tick marks below the ribbon (every 3 hours, or 4 hours when spanning > 16 hours).
    var ticks: [Int] {
        let step = minutes.count > 16 * 60 ? 240 : 180
        return Array(stride(from: minutes.lowerBound, through: minutes.upperBound - 60, by: step))
    }
}

/// Combined time inputs and draggable horizontal day track showing surrounding events.
struct TimeRibbon: View {
    @Environment(AppModel.self) private var model
    @ScaledMetric(relativeTo: .body) private var trackHeight = Theme.Editor.trackHeight
    /// Active drag state; locks the ribbon scale until release.
    @State private var drag: Drag?

    let form: EventForm
    /// Peer timed events rendered as context marks on the track.
    let others: [OccurrenceView]

    private struct Drag {
        let part: RibbonScale.Part
        let event: Range<Int>
        let scale: RibbonScale
    }

    var body: some View {
        let event = self.event
        let scale = drag?.scale ?? RibbonScale(showing: event)
        VStack(alignment: .leading, spacing: Theme.Space.l) {
            TimeRangeFields(form: form)
            track(event, scale)
                .frame(height: trackHeight)
                .environment(\.layoutDirection, .leftToRight)
            ticks(scale)
                .environment(\.layoutDirection, .leftToRight)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 13)
        .background(.dazeLane, in: .rect(cornerRadius: Theme.Radius.panel))
    }

    private var event: Range<Int> {
        let start = form.start.minuteOfDay
        return start..<max(start, start + (form.end - form.start))
    }

    private func track(_ event: Range<Int>, _ scale: RibbonScale) -> some View {
        GeometryReader { proxy in
            let width = proxy.size.width
            let midnight = WallTime(day: form.start.day, minuteOfDay: 0).minutes
            ZStack(alignment: .leading) {
                RoundedRectangle(cornerRadius: Theme.Radius.field).fill(.dazeCard)
                ForEach(others.filter { $0.allDay == nil }, id: \.id) { other in
                    let span = other.wallSpan(in: form.clock)
                    let left = scale.x(max(span.start - midnight, scale.minutes.lowerBound), width: width)
                    let right = scale.x(min(span.end - midnight, scale.minutes.upperBound), width: width)
                    if right > left {
                        RibbonMark(hex: other.color)
                            .frame(width: max(6, right - left - 1), height: 16)
                            .offset(x: left)
                    }
                }
                RibbonBlock()
                    .frame(width: max(16, scale.x(event.upperBound, width: width) - scale.x(event.lowerBound, width: width)))
                    .offset(x: scale.x(event.lowerBound, width: width))
            }
            .contentShape(.rect)
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { value in dragged(value, event, scale, width) }
                    .onEnded { value in
                        // Clicking outside the block centers the event at that time.
                        if drag == nil { move(to: scale.minute(x: value.location.x, width: width), scale) }
                        drag = nil
                    }
            )
            #if os(macOS)
                .pointerStyle(.grabIdle)
            #endif
        }
        // Redundant for VoiceOver; covered by `TimeRangeFields` above.
        .accessibilityHidden(true)
    }

    private func dragged(
        _ value: DragGesture.Value, _ event: Range<Int>, _ scale: RibbonScale, _ width: CGFloat
    ) {
        if drag == nil {
            guard
                let part = scale.part(
                    at: value.startLocation.x, of: event, width: width,
                    reach: Theme.Editor.gripReach)
            else { return }
            drag = Drag(part: part, event: event, scale: scale)
        }
        guard let drag, abs(value.translation.width) > 1 else { return }
        let offset = scale.minute(x: value.translation.width, width: width) - scale.minutes.lowerBound
        set(scale.dragging(drag.part, of: drag.event, by: offset))
    }

    private func move(to minute: Int, _ scale: RibbonScale) {
        set(scale.dragging(.whole, of: event, by: minute - event.lowerBound - event.count / 2))
    }

    private func set(_ event: Range<Int>) {
        let day = form.start.day
        if event.lowerBound != form.start.minuteOfDay {
            form.setStart(WallTime(day: day, minuteOfDay: event.lowerBound))
        }
        let end = WallTime(day: day, minuteOfDay: event.upperBound)
        if end != form.end { form.setEnd(end) }
    }

    private func ticks(_ scale: RibbonScale) -> some View {
        GeometryReader { proxy in
            ForEach(scale.ticks, id: \.self) { tick in
                let x = scale.x(tick, width: proxy.size.width)
                Text(form.context.hourName(tick / 60))
                    .fixedSize()
                    // Left-align the first tick with the track edge; center subsequent ticks under their hour.
                    .alignmentGuide(.leading) { tick == scale.minutes.lowerBound ? 0 : $0.width / 2 }
                    .frame(width: 0, alignment: .leading)
                    .offset(x: x)
            }
        }
        .font(Theme.Typeface.hour)
        .foregroundStyle(.dazeMuted)
        .frame(height: 14)
        .accessibilityHidden(true)
    }
}

nonisolated extension DateContext {
    /// "08" or "8 AM".
    func hourName(_ hour: Int) -> String {
        WallTime(minutes: hour * 60).gmtDate.formatted(wallClock.style.hour())
    }
}

private struct RibbonMark: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    let hex: String

    var body: some View {
        Pill()
            .fill(EventPalette(hex: hex, colorScheme, contrast).fill.color)
            .opacity(0.75)
    }
}

private struct RibbonBlock: View {
    var body: some View {
        RoundedRectangle(cornerRadius: Theme.Radius.field)
            .fill(.dazeAccent)
            .overlay(alignment: .leading) { grip.padding(.leading, 5) }
            .overlay(alignment: .trailing) { grip.padding(.trailing, 5) }
    }

    private var grip: some View {
        Pill().fill(.dazeOnAccent).frame(width: 3.5, height: 22)
    }
}

/// Editable start and end time inputs with an optional duration readout.
struct TimeRangeFields: View {
    @State private var ends = TimePadSession()

    let form: EventForm

    var body: some View {
        let isInvalid = form.problem(in: .time) != nil
        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.s) {
            TimeField(
                label: "Starts", minute: form.start.minuteOfDay, context: form.context,
                isInvalid: isInvalid, next: ends
            ) { form.setStart(WallTime(day: form.start.day, minuteOfDay: $0)) }
            Text(verbatim: "–").accessibilityHidden(true)
            TimeField(
                label: "Ends", minute: form.end.minuteOfDay, context: form.context,
                isInvalid: isInvalid, session: ends
            ) { form.setEndMinute($0) }
            Spacer(minLength: Theme.Space.s)
            if !form.hasTwoZones, form.end > form.start {
                Text(length)
                    .font(Theme.Typeface.body)
                    .foregroundStyle(.dazeMuted)
                    .lineLimit(1)
            }
        }
        .font(Theme.Typeface.ribbon)
    }

    private var length: String {
        Duration.seconds((form.end - form.start) * 60).formatted(
            .units(allowed: [.days, .hours, .minutes], width: .abbreviated)
                .locale(form.context.calendar.locale ?? .current))
    }
}
