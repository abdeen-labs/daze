import DazeFFI
import SwiftUI

extension View {
    /// Animates row expansion, collapse, and reload updates across an agenda list so rows below
    /// an expanded item shift smoothly.
    func animatesAgenda() -> some View { modifier(AgendaMotion()) }
}

private struct AgendaMotion: ViewModifier {
    @Environment(AppModel.self) private var model

    func body(content: Content) -> some View {
        content
            .motion(Theme.Motion.slide, value: model.openDetail)
            .motion(Theme.Motion.slide, value: model.reminders.openDetail)
            .motion(Theme.Motion.slide, value: model.reloads)
            .motion(Theme.Motion.slide, value: model.reminders.reloads)
    }
}

extension AnyTransition {
    /// Inline expansion transition for an agenda row's detail view.
    static var opensInPlace: AnyTransition {
        AnyTransition(GrowTransition(scale: 0.96, anchor: .top))
    }
}

/// Vertical list of a day's events, with a current-time indicator line when showing today.
struct AgendaDay: View {
    @Environment(AppModel.self) private var model

    let section: Agenda.Section
    var anchor = DetailPresentation.Anchor.agenda
    /// Opens an event elsewhere instead of expanding its row.
    var opening: ((OccurrenceView) -> Void)?

    var body: some View {
        TimelineView(.everyMinute) { timeline in
            let nowMs = model.clock.now(timeline.date).ms
            let nowIndex = section.day == model.clock.today ? section.rowsBefore(nowMs: nowMs) : nil
            VStack(spacing: 0) {
                ForEach(Array(section.rows.enumerated()), id: \.element.id) { index, row in
                    if index == nowIndex { AgendaNowLine(nowMs: nowMs) }
                    AgendaEventRow(row: row, anchor: anchor, nowMs: nowMs, opening: opening)
                }
                if nowIndex == section.rows.count { AgendaNowLine(nowMs: nowMs) }
            }
        }
    }
}

private struct AgendaNowLine: View {
    @Environment(AppModel.self) private var model

    let nowMs: Int64

    var body: some View {
        HStack(spacing: Theme.Space.s) {
            AgendaTime(text: model.clock.context.time(ms: nowMs))
                .fontWeight(.bold)
                .foregroundStyle(.dazeAccent)
            Pill().fill(.dazeAccent).frame(height: Theme.Grid.nowLine)
        }
        .padding(.horizontal, Theme.Agenda.margin)
        .frame(minHeight: 22)
        .accessibilityHidden(true)
    }
}

/// Fixed-width leading time column sized for the active clock format.
private struct AgendaTime: View {
    @Environment(AppModel.self) private var model
    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

    let text: String

    var body: some View {
        Text(text)
            .monospacedDigit()
            .lineLimit(1)
            .minimumScaleFactor(0.6)
            .frame(width: Theme.Agenda.timeColumn(in: model.clock.context) * scale, alignment: .leading)
    }
}

extension Theme.Agenda {
    /// 12-hour clock strings need extra width for AM/PM.
    static func timeColumn(in context: DateContext) -> CGFloat {
        let cycle = context.calendar.locale?.hourCycle
        let isLong = cycle == .oneToTwelve || cycle == .zeroToEleven
        return isLong ? timeColumn + 14 : timeColumn
    }
}

/// Single agenda row that expands inline when opened unless an `opening` handler is provided.
struct AgendaEventRow: View {
    @Environment(AppModel.self) private var model

    let row: Agenda.Row
    let anchor: DetailPresentation.Anchor
    var nowMs: Int64?
    var opening: ((OccurrenceView) -> Void)?

    var body: some View {
        let occurrence = row.occurrence
        let presentation = DetailPresentation(occurrenceID: occurrence.id, anchor: anchor)
        let isOpen = model.openDetail == presentation
        let isSelected = model.selectedOccurrenceID == occurrence.id
        let nowMs = nowMs ?? model.clock.now().ms
        let isJoinable = occurrence.isJoinable(nowMs: nowMs)
        Group {
            if isOpen {
                OpenAgendaEvent(row: row) { model.openDetail = nil }
                    .padding(.vertical, 3)
                    .transition(.opensInPlace)
            } else {
                AgendaEventLine(
                    row: row, isSelected: isSelected, isPast: occurrence.isPast(nowMs: nowMs),
                    isJoinable: isJoinable)
                    .onTapGesture {
                        // Touch screens have no double-click, so open immediately.
                        #if os(macOS)
                            model.click(
                                occurrence, count: currentClickCount, on: row.day, anchor: anchor)
                        #else
                            open()
                        #endif
                    }
                    .contextMenu { EventMenuItems(occurrence: occurrence, open: open) }
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(
                        occurrence.accessibilityDescription(
                            calendarName: model.calendar(id: occurrence.calendarId)?.name,
                            in: model.clock.context))
                    .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : .isButton)
                    .accessibilityAction { open() }
                    .accessibilityActions {
                        if isJoinable {
                            Button("Join call") { Task { await model.join(occurrence) } }
                        }
                    }
                    .transition(.opacity)
            }
        }
    }

    private func open() {
        if let opening { return opening(row.occurrence) }
        model.select(row.occurrence, on: row.day)
        model.openDetail = DetailPresentation(occurrenceID: row.occurrence.id, anchor: anchor)
    }
}

private struct AgendaEventLine: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var isHovered = false

    let row: Agenda.Row
    let isSelected: Bool
    let isPast: Bool
    let isJoinable: Bool

    /// Large text leaves no room for Join beside the title.
    private var titleLayout: AnyLayout {
        typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: Theme.Space.s))
            : AnyLayout(HStackLayout(spacing: 10))
    }

    var body: some View {
        let occurrence = row.occurrence
        let isDeclined = occurrence.treatment == .declined
        HStack(spacing: 10) {
            AgendaTime(text: row.time.shortWording(in: model.clock.context))
                .foregroundStyle(.dazeMuted)
            CalendarDot(
                hex: occurrence.color, size: Theme.Event.dot,
                isHollow: occurrence.treatment == .tentative)
                .opacity(isDeclined ? 0.4 : 1)
            titleLayout {
                Text(occurrence.displayTitle)
                    .fontWeight(.semibold)
                    .strikethrough(isDeclined)
                    .giftForBirthday(occurrence.isBirthday)
                    .foregroundStyle(isPast || isDeclined ? .dazeMuted : .dazeInk)
                    #if os(macOS)
                        .lineLimit(1)
                        .help(occurrence.displayTitle)
                    #endif
                    .frame(maxWidth: .infinity, alignment: .leading)
                if isJoinable { JoinCallButton(occurrence: occurrence) }
            }
        }
        .padding(.horizontal, Theme.Agenda.margin)
        .padding(.vertical, 3)
        .frame(minHeight: Theme.Agenda.row)
        .background {
            Pill().fill(.dazeInk.opacity(isSelected ? 0.09 : isHovered ? 0.05 : 0))
                .animation(Theme.Motion.hover, value: isHovered)
                .animation(Theme.Motion.hover, value: isSelected)
        }
        .contentShape(.rect)
        .onHover { isHovered = $0 }
    }
}

/// Inline expanded event card inside an agenda list.
private struct OpenAgendaEvent: View {
    @Environment(AppModel.self) private var model
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    let row: Agenda.Row
    let close: () -> Void

    var body: some View {
        let occurrence = row.occurrence
        let palette = EventPalette(hex: occurrence.color, colorScheme, contrast)
        EventDetailReader(occurrence: occurrence, animatesLoading: true) { detail, more, failure in
            VStack(alignment: .leading, spacing: 0) {
                TitleWithActions {
                    Text(occurrence.displayTitle)
                        .font(Theme.Typeface.openTitle)
                        .strikethrough(occurrence.treatment == .declined)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                } actions: {
                    EventCardActions(
                        occurrence: occurrence, palette: palette, font: Theme.Typeface.openTitle)
                }
                Text(time(detail)).padding(.top, 3)
                if let place = place(detail) {
                    Text(place).padding(.top, 3)
                }
                if let notes = detail?.notes, !notes.isEmpty {
                    Text(WebLink.linked(notes)).lineLimit(4).padding(.top, 3)
                }
                if let failure { Text(failure).padding(.top, 3) }
                EventActions(
                    occurrence: occurrence, detail: detail, more: more, palette: palette)
                    .padding(.top, Theme.Space.l)
            }
            // Applied beside every line so all rows align with the title's leading edge.
            .giftForBirthday(occurrence.isBirthday, size: 18)
            .fixedSize(horizontal: false, vertical: true)
        }
        .foregroundStyle(palette.text.color)
        // Matches the horizontal margin of surrounding rows so text aligns along one edge.
        .padding(.horizontal, Theme.Agenda.margin)
        .padding(.vertical, 14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.fill.color, in: .rect(cornerRadius: 20))
        .contentShape(.rect(cornerRadius: 20))
        .onTapGesture {
            #if os(macOS)
                if currentClickCount > 1 { model.edit(occurrence) } else { close() }
            #else
                close()
            #endif
        }
        .opensEventLinks()
        .accessibilityElement(children: .contain)
        .accessibilityAction(.escape, close)
    }

    private func time(_ detail: EventDetail?) -> String {
        let context = model.clock.context
        let time = row.time.wording(in: context)
        // Birthdays always repeat yearly, so omit the repeat text.
        guard !row.occurrence.isBirthday, let detail,
            let repeats = detail.repeats(on: row.day, in: context)
        else { return time }
        // Lowercase first character to embed mid-sentence.
        let locale = context.calendar.locale
        let words = repeats.prefix(1).lowercased(with: locale) + repeats.dropFirst()
        return String(localized: "\(time), \(words)", comment: "Event time followed by recurrence summary.")
    }

    /// "Studio 2 with Priya, Jordan, Morgan"
    private func place(_ detail: EventDetail?) -> String? {
        let location = (detail?.location ?? row.occurrence.location).flatMap { $0.isEmpty ? nil : $0 }
        let guests = (detail?.attendees ?? []).filter { !$0.isSelf && !$0.isResource }
        guard !guests.isEmpty else { return location }
        let formatter = PersonNameComponentsFormatter()
        formatter.style = .short
        var names = guests.prefix(4).map { guest in
            formatter.personNameComponents(from: guest.displayName)?.givenName ?? guest.displayName
        }
        if guests.count > 4 {
            names.append(String(localized: "\(guests.count - 4) more", comment: "Overflow count of additional guests."))
        }
        let people = names.formatted(.list(type: .and, width: .narrow))
        guard let location else {
            return String(localized: "With \(people)", comment: "Invited guests list.")
        }
        return String(localized: "\(location) with \(people)", comment: "Event location followed by invited guests.")
    }
}
