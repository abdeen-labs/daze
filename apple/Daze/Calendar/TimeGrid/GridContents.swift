import DazeFFI
import SwiftUI

/// Precomputed layout and display data for a timed event block.
nonisolated struct GridBlock: Identifiable, Equatable {
    let placed: OverlapLayout.Placed
    let occurrence: OccurrenceView
    let span: WallSpan
    let time: String

    var id: String { placed.id }

    /// Computes overlap-resolved blocks for timed occurrences within `days` without an overflow cap.
    static func blocks(
        of occurrences: [OccurrenceView], on days: Range<Day>, hourHeight: CGFloat,
        in context: DateContext
    ) -> [GridBlock] {
        GridContents(
            occurrences, [], in: TimeGridGeometry(days: days, width: 0, hourHeight: hourHeight),
            context: context, hidesCrowds: false
        ).blocks
    }
}

/// Laid-out timed events and reminders for a range of grid days. Items share column width per day,
/// collapsing overflow beyond the readable column limit into "+N more" blocks.
nonisolated struct GridContents {
    /// Events and reminders collapsed into a single "+N more" overflow block.
    struct More: Identifiable {
        let placed: OverlapLayout.Placed
        var occurrences: [OccurrenceView] = []
        var reminders: [ReminderEntry] = []

        var id: String { placed.id }
        var day: Day { placed.piece.day }
        var count: Int { occurrences.count + reminders.count }
    }

    private(set) var blocks: [GridBlock] = []
    private(set) var reminders: [ReminderStacks.Placed] = []
    private(set) var more: [More] = []

    /// `geometry` must have the actual grid width to determine the maximum side-by-side columns.
    /// `kept` specifies an event or reminder ID pinned outside "+N more" overflow blocks.
    init(
        _ occurrences: [OccurrenceView], _ entries: [ReminderEntry], in geometry: TimeGridGeometry,
        context: DateContext, keeping kept: String? = nil, hidesCrowds: Bool = true
    ) {
        var sources: [String: (occurrence: OccurrenceView, span: WallSpan, time: String)] = [:]
        var pieces: [WallSpan.Piece] = []
        for occurrence in occurrences.mayTouch(geometry.days, in: context)
        where !LayoutItem(occurrence, in: context).isBar {
            let span = occurrence.wallSpan(in: context)
            let own = span.pieces(of: occurrence.id, in: geometry.days)
            guard !own.isEmpty else { continue }
            pieces += own
            sources[occurrence.id] = (occurrence, span, occurrence.timeOfDay(in: context))
        }
        let chips = Dictionary(
            ReminderStacks.place(entries, in: geometry, height: geometry.density.reminderChip)
                .map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        pieces += chips.values.map(geometry.piece)
        let keptPiece = kept.map { kept in
            chips.values.first { $0.entries.contains { $0.id == kept } }?.id ?? kept
        }

        let minimum = TimeGridGeometry.minimumMinutes(hourHeight: geometry.hourHeight)
        let byDay = Dictionary(grouping: pieces, by: \.day).sorted { $0.key < $1.key }
        for (day, pieces) in byDay {
            let arrangement = OverlapLayout.place(
                pieces, minimum: minimum, most: hidesCrowds ? geometry.mostColumns(on: day) : .max,
                keeping: keptPiece)
            for placed in arrangement.shown {
                if let source = sources[placed.piece.occurrenceID] {
                    blocks.append(
                        GridBlock(
                            placed: placed, occurrence: source.occurrence, span: source.span,
                            time: source.time))
                } else if var chip = chips[placed.piece.occurrenceID] {
                    (chip.column, chip.width, chip.columnCount) =
                        (placed.column, placed.width, placed.columnCount)
                    reminders.append(chip)
                }
            }
            more += arrangement.more.map { crowd in
                More(
                    placed: crowd.placed,
                    occurrences: crowd.hidden.compactMap { sources[$0]?.occurrence },
                    reminders: crowd.hidden.flatMap { chips[$0]?.entries ?? [] })
            }
        }
    }
}

/// State for an open "+N more" popover, preserving the pinned item ID so selecting a row does not
/// reflow the underlying grid columns.
nonisolated struct OpenMore: Equatable, Sendable {
    let id: String
    let kept: String?
}

nonisolated extension [OccurrenceView] {
    /// Quickly leaves out occurrences that are nowhere near `days`, because converting each one's
    /// times to dates is slow. Callers still check the exact days; the extra day on each side covers
    /// all-day events from another time zone.
    func mayTouch(_ days: Range<Day>, in context: DateContext) -> Self {
        let instants = context.instants(in: days.lowerBound - 1..<days.upperBound + 1)
        return filter { $0.startMs < instants.upperBound && $0.endMs >= instants.lowerBound }
    }
}

extension AppModel {
    /// Event or reminder ID kept visible in the time grid instead of collapsing into "+N more".
    var keptInGrid: String? {
        if let openMore { return openMore.kept }
        return editedOccurrenceID ?? selectedOccurrenceID ?? reminders.selectedID
    }
}

/// Renders "+N more" overflow blocks inside a `TimeGridLayout`.
struct MoreBlocks: View {
    let more: [GridContents.More]
    let geometry: TimeGridGeometry
    /// Custom tap handler overriding the default overflow popover.
    var open: ((GridContents.More) -> Void)?

    var body: some View {
        ForEach(more) { more in
            let piece = more.placed.piece
            MoreBlock(
                more: more, height: geometry.blockHeight(of: piece),
                open: open.map { open in { open(more) } })
                .timeGridSlot(.block(more.placed))
                .accessibilitySortPriority(geometry.priority(of: piece) - 0.5)
        }
    }
}

extension TimeGridGeometry {
    /// VoiceOver sort priority: left-to-right by day, then top-to-bottom by start minute.
    func priority(of piece: WallSpan.Piece) -> Double {
        Double(piece.day.distance(to: days.upperBound) * 10_000 - piece.start)
    }
}

/// Displays "+N more", falling back to "+N" when horizontal space is constrained.
struct MoreLabel: View {
    @Environment(\.gridDensity) private var density

    let count: Int

    var body: some View {
        ViewThatFits(in: .horizontal) {
            Text("+\(count) more")
                .fixedSize()
                .padding(.horizontal, density.eventInset.width)
                .frame(maxWidth: .infinity, alignment: .leading)
            Text(verbatim: "+\(count)")
                .fixedSize()
                .frame(maxWidth: .infinity)
        }
        .font(density.eventFont)
        .fontWeight(.semibold)
        .foregroundStyle(.dazeInk)
        .frame(maxHeight: .infinity)
    }
}

/// Overflow tile replacing timed items that exceed the column limit; tapping reveals the hidden
/// items.
private struct MoreBlock: View {
    @Environment(AppModel.self) private var model
    @Environment(\.gridDensity) private var density

    let more: GridContents.More
    let height: CGFloat
    /// Custom tap handler overriding the default overflow popover.
    var open: (() -> Void)?

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: min(density.blockRadius, height / 2))
        MoreLabel(count: more.count)
            .background { shape.fill(.dazeCard).strokeBorder(.dazeLine, lineWidth: 1) }
            .hoverShade(shape)
            .contentShape(shape)
            .onTapGesture(perform: press)
            .floating(isPresented: isOpen) { list }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(
                more.reminders.isEmpty
                    ? Text(
                        "^[\(more.count) more event](inflect: true)",
                        comment: "VoiceOver: count of hidden events on a day.")
                    : Text(
                        "^[\(more.count) more item](inflect: true)",
                        comment: "VoiceOver: count of hidden events and reminders on a day."))
            .accessibilityAddTraits(.isButton)
            .accessibilityAction(.default, press)
    }

    private func press() {
        if let open { return open() }
        let kept = model.keptInGrid
        model.closePopovers()
        model.openMore = OpenMore(id: more.id, kept: kept)
    }

    private var isOpen: Binding<Bool> {
        Binding {
            model.openMore?.id == more.id
        } set: { shown in
            if !shown, model.openMore?.id == more.id { model.openMore = nil }
        }
    }

    private var list: some View {
        #if os(macOS)
            DayEventsList(day: more.day, occurrences: more.occurrences, reminders: more.reminders)
        #else
            PhoneMoreList(more: more)
        #endif
    }
}
