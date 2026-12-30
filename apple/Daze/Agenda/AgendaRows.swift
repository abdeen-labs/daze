import DazeFFI
import SwiftUI

/// The events of one day in a column, with a line at the current time when it is today.
struct AgendaDay: View {
    @Environment(AppModel.self) private var model

    let section: Agenda.Section
    var anchor = DetailPresentation.Anchor.agenda

    var body: some View {
        TimelineView(.everyMinute) { timeline in
            let nowMs = model.clock.now(timeline.date).ms
            let nowIndex = section.day == model.clock.today ? section.rowsBefore(nowMs: nowMs) : nil
            VStack(spacing: 0) {
                ForEach(Array(section.rows.enumerated()), id: \.element.id) { index, row in
                    if index == nowIndex { AgendaNowLine(nowMs: nowMs) }
                    AgendaEventRow(row: row, anchor: anchor, nowMs: nowMs)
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

/// The column of times, as wide as the clock needs.
private struct AgendaTime: View {
    @Environment(AppModel.self) private var model
    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

    let text: String

    var body: some View {
        Text(text)
            .monospacedDigit()
            .lineLimit(1)
            .minimumScaleFactor(0.75)
            .frame(width: Theme.Agenda.timeColumn(in: model.clock.context) * scale, alignment: .leading)
    }
}

extension Theme.Agenda {
    /// "12:30 PM" needs more room than "12:30".
    static func timeColumn(in context: DateContext) -> CGFloat {
        let cycle = context.calendar.locale?.hourCycle
        let isLong = cycle == .oneToTwelve || cycle == .zeroToEleven
        return isLong ? timeColumn + 14 : timeColumn
    }
}

/// An event in a list. A click opens it in place, in its color.
struct AgendaEventRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    let row: Agenda.Row
    let anchor: DetailPresentation.Anchor
    var nowMs: Int64?

    var body: some View {
        let occurrence = row.occurrence
        let presentation = DetailPresentation(occurrenceID: occurrence.id, anchor: anchor)
        let isOpen = model.openDetail == presentation
        let isSelected = model.selectedOccurrenceID == occurrence.id
        Group {
            if isOpen {
                OpenAgendaEvent(row: row) { model.openDetail = nil }
                    .padding(.vertical, 3)
                    .transition(.opacity)
            } else {
                AgendaEventLine(
                    row: row, isSelected: isSelected,
                    isPast: occurrence.isPast(nowMs: nowMs ?? model.clock.now().ms))
                    .onTapGesture {
                        // Nothing to wait for on a touch screen, which has no double-click.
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
                    .transition(.opacity)
            }
        }
        .animation(reduceMotion ? nil : Theme.Motion.slide, value: isOpen)
    }

    private func open() {
        model.select(row.occurrence, on: row.day)
        model.openDetail = DetailPresentation(occurrenceID: row.occurrence.id, anchor: anchor)
    }
}

private struct AgendaEventLine: View {
    @Environment(AppModel.self) private var model
    @State private var isHovered = false

    let row: Agenda.Row
    let isSelected: Bool
    let isPast: Bool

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
            Text(occurrence.displayTitle)
                .fontWeight(.semibold)
                .strikethrough(isDeclined)
                .foregroundStyle(isPast || isDeclined ? .dazeMuted : .dazeInk)
                #if os(macOS)
                    .lineLimit(1)
                    .help(occurrence.displayTitle)
                #endif
            Spacer(minLength: 0)
        }
        .padding(.horizontal, Theme.Agenda.margin)
        .padding(.vertical, 3)
        .frame(minHeight: Theme.Agenda.row)
        .background {
            if isSelected || isHovered {
                Pill().fill(.dazeInk.opacity(isSelected ? 0.09 : 0.05))
            }
        }
        .contentShape(.rect)
        .onHover { isHovered = $0 }
    }
}

/// An event that is open in a list: what it is, and what can be done about it.
private struct OpenAgendaEvent: View {
    @Environment(AppModel.self) private var model
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    let row: Agenda.Row
    let close: () -> Void

    var body: some View {
        let occurrence = row.occurrence
        let palette = EventPalette(hex: occurrence.color, colorScheme, contrast)
        EventDetailReader(occurrence: occurrence) { detail, more, failure in
            VStack(alignment: .leading, spacing: 0) {
                HStack(alignment: .top, spacing: Theme.Space.s) {
                    Text(occurrence.displayTitle)
                        .font(Theme.Typeface.openTitle)
                        .strikethrough(occurrence.treatment == .declined)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Spacer(minLength: 0)
                    EventActionsMenu(occurrence: occurrence, palette: palette)
                        .padding(.top, -7)
                        .padding(.trailing, -8)
                }
                Text(time(detail))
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
            .fixedSize(horizontal: false, vertical: true)
        }
        .foregroundStyle(palette.text.color)
        .padding(14)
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
        guard let detail, let repeats = detail.repeats(on: row.day, in: context) else { return time }
        // In the middle of a sentence.
        let locale = context.calendar.locale
        let words = repeats.prefix(1).lowercased(with: locale) + repeats.dropFirst()
        return String(localized: "\(time), \(words)", comment: "An event's time, then how it repeats.")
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
            names.append(String(localized: "\(guests.count - 4) more", comment: "Guests left out of a list of names."))
        }
        let people = names.formatted(.list(type: .and, width: .narrow))
        guard let location else {
            return String(localized: "With \(people)", comment: "Who is invited to an event.")
        }
        return String(localized: "\(location) with \(people)", comment: "An event's place, then who is invited.")
    }
}
