import DazeFFI
import SwiftUI

/// Precomputed layout and display data for a timed event block.
nonisolated struct GridBlock: Identifiable {
    let placed: OverlapLayout.Placed
    let occurrence: OccurrenceView
    let span: WallSpan
    let time: String

    var id: String { placed.id }

    /// Computes overlap-resolved blocks for timed occurrences within `days`, however many overlap.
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

/// Everything timed on some days of the grid. Events and reminders share the width of their day,
/// and where too many overlap to be readable, the rest is behind "+N more".
nonisolated struct GridContents {
    /// The events and reminders behind one "+N more" block.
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

    /// `geometry` needs the real width, which decides how many events fit side by side. `kept` is
    /// the ID of an event or reminder that stays out of "+N more".
    init(
        _ occurrences: [OccurrenceView], _ entries: [ReminderEntry], in geometry: TimeGridGeometry,
        context: DateContext, keeping kept: String? = nil, hidesCrowds: Bool = true
    ) {
        var sources: [String: (occurrence: OccurrenceView, span: WallSpan, time: String)] = [:]
        var pieces: [WallSpan.Piece] = []
        for occurrence in occurrences where !LayoutItem(occurrence, in: context).isBar {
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

/// The time grid's open "+N more" list, and what was kept out of the block when it opened, so
/// that choosing a row in the list moves nothing behind it.
nonisolated struct OpenMore: Equatable, Sendable {
    let id: String
    let kept: String?
}

extension AppModel {
    /// The event or reminder that the time grid always shows, even where others are behind
    /// "+N more".
    var keptInGrid: String? {
        if let openMore { return openMore.kept }
        return editedOccurrenceID ?? selectedOccurrenceID ?? reminders.selectedID
    }
}

/// The "+N more" blocks of some days, placed inside a `TimeGridLayout`.
struct MoreBlocks: View {
    let more: [GridContents.More]
    let geometry: TimeGridGeometry
    /// Replaces opening the list.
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

/// "+N more", or "+N" where that does not fit.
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

/// "+N more" in the place of events that do not fit side by side. Pressing it lists them.
private struct MoreBlock: View {
    @Environment(AppModel.self) private var model
    @Environment(\.gridDensity) private var density

    let more: GridContents.More
    let height: CGFloat
    /// Replaces opening the list.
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
