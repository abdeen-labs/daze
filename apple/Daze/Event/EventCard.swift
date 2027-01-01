import DazeFFI
import SwiftUI

/// Asynchronously loads full event details and reloads when the occurrence or alert settings change.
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
    var animatesLoading = false
    /// Receives loaded details (nil while loading) and any error message.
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
            // Agenda rows expand inline and push rows below them, so animate loading there; cards
            // open around details that are usually available immediately.
            withAnimation(animatesLoading && !Theme.Motion.isReduced ? Theme.Motion.slide : nil) {
                (detail, more) = loaded
                failure = nil
            }
        } catch {
            guard !Task.isCancelled else { return }
            failure = UserNotice(error, during: .openEvent).message
        }
    }
}

/// Event detail card tinted with the event color; displays title and time immediately while loading
/// remaining details into reserved placeholder lines.
struct EventCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    let occurrence: OccurrenceView

    var body: some View {
        let palette = EventPalette(hex: occurrence.color, colorScheme, contrast)
        EventDetailReader(occurrence: occurrence) { detail, more, failure in
            VStack(alignment: .leading, spacing: 0) {
                #if os(macOS)
                    FittingScroll(maxHeight: Theme.Card.maxHeight) {
                        content(detail, more, failure, palette)
                    }
                #else
                    // On iOS the enclosing sheet provides scrolling.
                    content(detail, more, failure, palette)
                #endif
                EventActions(occurrence: occurrence, detail: detail, more: more, palette: palette)
                    .padding(.horizontal, Theme.Card.padding)
                    #if os(macOS)
                        .padding(.bottom, Theme.Card.padding)
                    #endif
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
            TitleWithActions {
                VStack(alignment: .leading, spacing: Theme.Space.m) {
                    if occurrence.isBirthday {
                        Icon(.gift, size: 30)
                            .frame(width: 56, height: 56)
                            .background(palette.raised.color, in: .circle)
                            .accessibilityElement()
                            .accessibilityLabel("Birthday")
                    }
                    Text(occurrence.displayTitle)
                        .font(Theme.Typeface.cardTitle)
                        .strikethrough(occurrence.treatment == .declined)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                        .accessibilityAddTraits(.isHeader)
                }
            } actions: {
                EventCardActions(
                    occurrence: occurrence, palette: palette, font: Theme.Typeface.cardTitle)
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

/// Conference join button and RSVP response buttons styled in the event palette.
struct EventActions: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL

    let occurrence: OccurrenceView
    let detail: EventDetail?
    let more: EventMoreView?
    let palette: EventPalette

    var body: some View {
        // Omit the view entirely when neither action is present so surrounding stack spacing collapses.
        if call != nil || reply != nil { buttons }
    }

    private var buttons: some View {
        VStack(spacing: Theme.Space.s) {
            if let (name, conference) = call {
                Button("Join \(name)", icon: .video) {
                    CallOpener.join(conference, openURL: openURL)
                }
                .buttonStyle(EventButtonStyle(palette: palette, isMain: true))
                #if os(macOS)
                    .help(destination(of: conference))
                #endif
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

    private var call: (name: String, conference: ConferenceView)? {
        guard let conference = detail?.conference, let url = WebLink.url(conference.url) else {
            return nil
        }
        return (conference.label ?? WebLink.displayName(url), conference)
    }

    #if os(macOS)
        private func destination(of conference: ConferenceView) -> String {
            let app = InstalledCallApp.name(for: conference, settings: .shared)
            let place =
                app.map { String(localized: "Opens in \($0)", comment: "The name of an app.") }
                ?? String(localized: "Opens in browser")
            return place + "\n" + conference.url
        }
    #endif

    /// Current user's RSVP status if the user can reply.
    private var reply: RsvpView? {
        guard more?.canReply == true, let own = detail?.attendees.first(where: \.isSelf),
            !own.isOrganizer
        else { return nil }
        return own.rsvp
    }
}

/// Edit and delete actions beside an event's title in `font`.
struct EventCardActions: View {
    @Environment(AppModel.self) private var model

    let occurrence: OccurrenceView
    let palette: EventPalette
    let font: Font

    var body: some View {
        if occurrence.canEdit {
            CardActions(
                options: "Event options", font: font,
                style: EventButtonStyle(palette: palette, isIcon: true),
                edit: { model.edit(occurrence) },
                copyWithoutGuests: occurrence.canCopyWithoutGuests
                    ? { model.copyWithoutGuests(occurrence) } : nil,
                delete: { model.delete(occurrence) })
        }
    }
}

/// Context menu items for an event.
struct EventMenuItems: View {
    @Environment(AppModel.self) private var model

    let occurrence: OccurrenceView
    let open: () -> Void

    var body: some View {
        Button("Open", action: open)
        if occurrence.hasConference {
            Button("Join call") { Task { await model.join(occurrence) } }
        }
        if occurrence.canEdit {
            Button("Edit…") { model.edit(occurrence) }
            if occurrence.canCopyWithoutGuests {
                Button("Copy without guests…") { model.copyWithoutGuests(occurrence) }
            }
            Divider()
            Button("Delete…", role: .destructive) { model.delete(occurrence) }
        }
    }
}

extension View {
    /// Restricts event links to validated web URLs.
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
