import DazeFFI
import SwiftUI

/// Loads what the calendar doesn't already know about an event, and loads it again when the
/// event is changed elsewhere, or its alerts are.
struct EventDetailReader<Content: View>: View {
    private struct LoadID: Equatable {
        let occurrence: OccurrenceView
        let alertsRevision: Int
    }

    @Environment(AppModel.self) private var model
    @State private var detail: EventDetail?
    @State private var more: EventMoreView?
    @State private var failure: String?

    let occurrence: OccurrenceView
    /// Gets nil details until they have loaded, or the reason they couldn't be.
    @ViewBuilder let content: (EventDetail?, EventMoreView?, _ failure: String?) -> Content

    var body: some View {
        content(detail, more, failure)
            .task(id: LoadID(occurrence: occurrence, alertsRevision: model.alertsRevision)) {
                await load()
            }
    }

    private func load() async {
        let (id, key) = (occurrence.eventId, occurrence.key)
        do {
            let loaded = try await model.engine.run {
                (
                    try $0.eventDetail(eventId: id, key: key),
                    try $0.eventMore(eventId: id, key: key)
                )
            }
            guard !Task.isCancelled else { return }
            (detail, more) = loaded
            failure = nil
        } catch {
            guard !Task.isCancelled else { return }
            failure = UserNotice(error, during: .openEvent).message
        }
    }
}

/// An event in words: its title and time at once, and the rest from `detail`, in lines that
/// were kept free for it.
struct EventDetailContent: View {
    let occurrence: OccurrenceView
    let detail: EventDetail?
    let more: EventMoreView?
    let failure: String?
    let calendar: CalendarView?
    let today: Day
    let context: DateContext
    let reply: (RsvpView) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Detail.rowSpacing) {
            DetailHeader(
                title: occurrence.displayTitle, color: occurrence.color,
                isStruck: occurrence.treatment == .declined,
                time: EventTimeWording(occurrence, time: detail?.time, today: today, in: context))
            if let detail {
                DetailRows(
                    detail: detail, more: more, reply: reply, isAllDay: occurrence.allDay != nil,
                    calendar: calendar, start: startDay, context: context)
            } else {
                DetailPlaceholder(occurrence: occurrence, calendar: calendar, failure: failure)
            }
        }
        .environment(
            \.openURL,
            OpenURLAction { url in WebLink.url(url) == nil ? .discarded : .systemAction })
    }

    /// The date the repeat rule counts from, on the event's own clock.
    private var startDay: Day {
        switch detail?.time {
        case .allDay(let start, _): Day(start)
        case .timed(let start, _, _, _): WallTime(start).day
        case nil: occurrence.days(in: context).lowerBound
        }
    }
}

private struct DetailHeader: View {
    @ScaledMetric(relativeTo: .body) private var iconColumn = Theme.Detail.iconColumn
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast

    let title: String
    let color: String
    let isStruck: Bool
    let time: EventTimeWording

    var body: some View {
        HStack(spacing: Theme.Space.m) {
            // In the rows' symbol column, so the title lines up with what is below it.
            EventBar(
                color: EventPalette(hex: color, scheme, contrast).mark.color,
                width: Theme.Detail.titleBar
            )
            .frame(width: iconColumn)
            words
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private var words: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xs) {
            Text(title)
                .font(Theme.Typeface.detailTitle)
                .strikethrough(isStruck)
                .textSelection(.enabled)
                .accessibilityAddTraits(.isHeader)
            VStack(alignment: .leading, spacing: 1) {
                Text(time.date)
                if let line = time.time { Text(line).monospacedDigit() }
                if let elsewhere = time.elsewhere {
                    Text(elsewhere)
                        .font(Theme.Typeface.note)
                        .foregroundStyle(.secondary)
                }
            }
            .accessibilityElement(children: .combine)
        }
    }
}

#if os(macOS)
    /// What a click on an event opens, in a popover on its chip.
    struct EventDetailPopover: View {
        @Environment(AppModel.self) private var model

        let occurrence: OccurrenceView

        var body: some View {
            EventDetailReader(occurrence: occurrence) { detail, more, failure in
                EventDetailCard(
                    occurrence: occurrence, detail: detail, more: more, failure: failure,
                    calendar: model.calendar(id: occurrence.calendarId), today: model.clock.today,
                    context: model.clock.context,
                    edit: { model.edit(occurrence) }, delete: { model.delete(occurrence) },
                    close: { model.openDetail = nil },
                    reply: { reply in Task { await model.reply(reply, to: occurrence) } })
            }
        }
    }

    /// The popover's contents.
    struct EventDetailCard: View {
        @State private var contentHeight: CGFloat = 120

        let occurrence: OccurrenceView
        let detail: EventDetail?
        var more: EventMoreView?
        let failure: String?
        let calendar: CalendarView?
        let today: Day
        let context: DateContext
        let edit: () -> Void
        let delete: () -> Void
        let close: () -> Void
        var reply: (RsvpView) -> Void = { _ in }

        var body: some View {
            VStack(spacing: 0) {
                ScrollView {
                    EventDetailContent(
                        occurrence: occurrence, detail: detail, more: more, failure: failure,
                        calendar: calendar, today: today, context: context, reply: reply
                    )
                    .padding(Theme.Space.xl)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .onGeometryChange(for: CGFloat.self, of: \.size.height) { contentHeight = $0 }
                }
                .scrollBounceBehavior(.basedOnSize)
                .frame(height: min(contentHeight, Theme.Detail.maxHeight))
                if occurrence.canEdit {
                    Rectangle().fill(.gridRow).frame(height: Theme.Space.hairline)
                    DetailActions(edit: edit, delete: delete)
                }
            }
            .frame(width: Theme.Detail.width)
            .onExitCommand(perform: close)
            .background { Shortcut(.escape, modifiers: [], perform: close) }
        }
    }

    /// The buttons along the bottom.
    private struct DetailActions: View {
        let edit: () -> Void
        let delete: () -> Void

        var body: some View {
            HStack {
                Button("Delete…", role: .destructive, action: delete)
                    .buttonStyle(.dazeQuiet)
                    .background { Shortcut(.deleteKey, modifiers: [], perform: delete) }
                Spacer()
                Button("Edit…", action: edit)
                    .buttonStyle(.dazeSecondary)
                    .keyboardShortcut(.defaultAction)
                    .background { Shortcut("e", modifiers: .command, perform: edit) }
            }
            .padding(Theme.Space.m)
        }
    }

    extension KeyEquivalent {
        /// What the Delete key sends. A button's shortcut doesn't match it with `.delete`.
        fileprivate static let deleteKey = KeyEquivalent("\u{7F}")
    }

    /// A key for something that has a button already, or for closing.
    private struct Shortcut: View {
        let key: KeyEquivalent
        let modifiers: EventModifiers
        let perform: () -> Void

        init(_ key: KeyEquivalent, modifiers: EventModifiers, perform: @escaping () -> Void) {
            self.key = key
            self.modifiers = modifiers
            self.perform = perform
        }

        var body: some View {
            Button("", action: perform)
                .keyboardShortcut(key, modifiers: modifiers)
                .buttonStyle(.plain)
                .opacity(0)
                .focusable(false)
                .accessibilityHidden(true)
        }
    }

    #if DEBUG
        #Preview("Event Details") {
            SampleDetailPreview()
                .sampleModel()
        }

        private struct SampleDetailPreview: View {
            @Environment(AppModel.self) private var model

            var body: some View {
                if let event = model.occurrences.first(where: { $0.title == "Roadmap review" }) {
                    EventDetailPopover(occurrence: event)
                }
            }
        }
    #endif
#endif
