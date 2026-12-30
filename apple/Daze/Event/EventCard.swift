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

/// An event on a card in its own color: its title and time at once, and the rest when it has
/// loaded, in lines that were kept free for it.
struct EventCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    #if os(macOS)
        @State private var contentHeight: CGFloat = 120
    #endif

    let occurrence: OccurrenceView

    var body: some View {
        let palette = EventPalette(hex: occurrence.color, colorScheme, contrast)
        EventDetailReader(occurrence: occurrence) { detail, more, failure in
            VStack(alignment: .leading, spacing: 0) {
                #if os(macOS)
                    ScrollView {
                        content(detail, more, failure, palette)
                            .onGeometryChange(for: CGFloat.self, of: \.size.height) {
                                contentHeight = $0
                            }
                    }
                    .scrollBounceBehavior(.basedOnSize)
                    .frame(maxHeight: min(contentHeight, Theme.Card.maxHeight))
                #else
                    // Its sheet scrolls all of it.
                    content(detail, more, failure, palette)
                #endif
                EventActions(occurrence: occurrence, detail: detail, more: more, palette: palette)
                    .padding(.horizontal, Theme.Card.padding)
            }
        }
        .foregroundStyle(palette.text.color)
        .tint(palette.text.color)
        .background(palette.fill.color)
        .opensEventLinks()
    }

    private func content(
        _ detail: EventDetail?, _ more: EventMoreView?, _ failure: String?, _ palette: EventPalette
    ) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            CardHeader(occurrence: occurrence, detail: detail, palette: palette)
            if let detail {
                DetailRows(
                    detail: detail, more: more, occurrence: occurrence,
                    calendar: model.calendar(id: occurrence.calendarId),
                    context: model.clock.context, palette: palette)
            } else {
                DetailPlaceholder(
                    occurrence: occurrence, calendar: model.calendar(id: occurrence.calendarId),
                    failure: failure)
            }
        }
        .padding(Theme.Card.padding)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct CardHeader: View {
    @Environment(AppModel.self) private var model

    let occurrence: OccurrenceView
    let detail: EventDetail?
    let palette: EventPalette

    var body: some View {
        let time = EventTimeWording(
            occurrence, time: detail?.time, today: model.clock.today, in: model.clock.context)
        VStack(alignment: .leading, spacing: Theme.Space.xs) {
            HStack(alignment: .top, spacing: Theme.Space.s) {
                Text(occurrence.displayTitle)
                    .font(Theme.Typeface.cardTitle)
                    .strikethrough(occurrence.treatment == .declined)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                EventActionsMenu(occurrence: occurrence, palette: palette)
                    .padding(.top, -4)
                    .padding(.trailing, -8)
            }
            VStack(alignment: .leading, spacing: 1) {
                Text(time.oneLine).font(Theme.Typeface.text(14, .medium)).monospacedDigit()
                if let elsewhere = time.elsewhere {
                    Text(elsewhere).font(Theme.Typeface.note).opacity(0.8)
                }
            }
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityElement(children: .combine)
        }
    }
}

/// Joining the call and answering the invitation, as buttons in the event's color.
struct EventActions: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL

    let occurrence: OccurrenceView
    let detail: EventDetail?
    let more: EventMoreView?
    let palette: EventPalette

    var body: some View {
        // An event with neither takes no room for them.
        if call != nil || reply != nil {
            buttons
                #if os(macOS)
                    .padding(.bottom, Theme.Card.padding)
                #endif
        }
    }

    private var buttons: some View {
        VStack(spacing: Theme.Space.s) {
            if let (name, url) = call {
                Button("Join \(name)", icon: .video) {
                    openURL(url)
                }
                .buttonStyle(EventButtonStyle(palette: palette, isMain: true))
                .help(url.absoluteString)
            }
            if let reply {
                HStack(spacing: Theme.Space.s) {
                    ForEach([RsvpView.accepted, .tentative, .declined], id: \.self) { answer in
                        let isSelected = answer == reply
                        Button {
                            guard !isSelected else { return }
                            Task { await model.reply(answer, to: occurrence) }
                        } label: {
                            Text(answer.label)
                        }
                        .buttonStyle(EventButtonStyle(palette: palette, isSelected: isSelected))
                        .accessibilityAddTraits(isSelected ? .isSelected : [])
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel("Your reply")
            }
        }
    }

    private var call: (name: String, url: URL)? {
        guard let conference = detail?.conference, let url = WebLink.url(conference.url) else {
            return nil
        }
        return (conference.label ?? WebLink.displayName(url), url)
    }

    /// The current answer, when the user can give one.
    private var reply: RsvpView? {
        guard more?.canReply == true, let own = detail?.attendees.first(where: \.isSelf),
            !own.isOrganizer
        else { return nil }
        return own.rsvp
    }
}

/// "…" with what can be done to an event.
struct EventActionsMenu: View {
    @Environment(AppModel.self) private var model

    let occurrence: OccurrenceView
    let palette: EventPalette

    var body: some View {
        if occurrence.canEdit {
            ActionMenu(style: EventButtonStyle(palette: palette, isIcon: true)) {
                Label("Event options", icon: .more)
            } rows: {
                CommandButton("Edit", icon: .pencil) { model.edit(occurrence) }
                CommandButton("Delete", icon: .trash, role: .destructive) { model.delete(occurrence) }
            }
        }
    }
}

/// The commands on an event, for its context menu.
struct EventMenuItems: View {
    @Environment(AppModel.self) private var model

    let occurrence: OccurrenceView
    let open: () -> Void

    var body: some View {
        Button("Open", action: open)
        if occurrence.canEdit {
            Button("Edit…") { model.edit(occurrence) }
            Divider()
            Button("Delete…", role: .destructive) { model.delete(occurrence) }
        }
    }
}

extension View {
    /// Only web addresses are opened from what an event says.
    func opensEventLinks() -> some View {
        environment(
            \.openURL,
            OpenURLAction { url in WebLink.url(url) == nil ? .discarded : .systemAction })
    }
}

#if DEBUG
    #Preview("Event card") {
        SampleCardPreview()
            .sampleModel()
    }

    private struct SampleCardPreview: View {
        @Environment(AppModel.self) private var model

        var body: some View {
            if let event = model.occurrences.first(where: { $0.title == "Roadmap review" }) {
                EventCard(occurrence: event)
                    .frame(width: Theme.Card.width)
                    .floatingCard()
                    .padding(40)
                    .floatingHost()
            }
        }
    }
#endif
