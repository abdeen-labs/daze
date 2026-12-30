import DazeFFI
import SwiftUI

/// Everything below the title and time, most important first. Empty things are left out.
struct DetailRows: View {
    let detail: EventDetail
    var more: EventMoreView?
    var reply: (RsvpView) -> Void = { _ in }
    let isAllDay: Bool
    let calendar: CalendarView?
    let start: Day
    let context: DateContext

    var body: some View {
        if detail.eventType != .default {
            DetailRow("Kind", systemImage: "tag") {
                VStack(alignment: .leading, spacing: 1) {
                    Text(detail.eventType.label)
                    ForEach(kindSettings, id: \.self) {
                        Text($0).foregroundStyle(.secondary)
                    }
                }
            }
        }
        if let repeats {
            DetailRow("Repeats", systemImage: "repeat") { Text(repeats) }
        }
        if let calendar { CalendarLine(name: calendar.name, color: calendar.color) }
        if let location = detail.location, !location.isEmpty {
            DetailRow("Location", systemImage: "mappin.and.ellipse") {
                Text(WebLink.linked(location)).textSelection(.enabled)
            }
        }
        if let conference = detail.conference, let url = WebLink.url(conference.url) {
            ConferenceLine(url: url, label: conference.label)
        } else if more?.isMeetingPending == true {
            DetailRow("Video Call", systemImage: "video") {
                Text("Google is making the Meet link").foregroundStyle(.secondary)
            }
        }
        if let url = WebLink.url(detail.url), detail.url != detail.conference?.url {
            DetailRow("Link", systemImage: "link") {
                Link(WebLink.displayName(url), destination: url)
                    .help(url.absoluteString)
            }
        }
        if let organizer = detail.organizer,
            !detail.attendees.contains(where: \.isOrganizer), !organizer.isSelf
        {
            DetailRow("Organizer", systemImage: "person") {
                Text("Organized by \(organizer.displayName)").help(organizer.email ?? "")
            }
        }
        if let own = detail.attendees.first(where: \.isSelf), !own.isOrganizer,
            let more, more.canReply
        {
            ReplyRow(current: own.rsvp, comment: more.replyComment, reply: reply)
        }
        if !detail.attendees.isEmpty {
            GuestRows(guests: detail.attendees, showsOwnReply: more?.canReply != true)
        }
        if let notes = detail.notes, !notes.isEmpty {
            DetailRow("Notes", systemImage: "text.alignleft") {
                Text(WebLink.linked(notes)).textSelection(.enabled)
            }
        }
        let attachments = AttachmentLink.links(to: detail.attachments)
        if !attachments.isEmpty {
            DetailRow("Attachments", systemImage: "paperclip") {
                VStack(alignment: .leading, spacing: Theme.Space.xs) {
                    ForEach(attachments) { attachment in
                        Link(attachment.name, destination: attachment.url)
                            .help(attachment.url.absoluteString)
                    }
                }
            }
        }
        if !detail.effectiveAlerts.isEmpty {
            DetailRow("Alerts", systemImage: "bell") {
                VStack(alignment: .leading, spacing: 1) {
                    ForEach(alerts, id: \.self) { Text($0) }
                }
            }
        }
        if !status.isEmpty {
            DetailRow("Status", systemImage: "info.circle") {
                Text(status.formatted(.list(type: .and, width: .narrow)))
            }
        }
    }

    private var repeats: String? {
        switch detail.repeat {
        case .none:
            // An occurrence can know that it repeats without knowing the rule.
            detail.isRecurring ? String(localized: "Part of a repeating event") : nil
        case .custom(_, let summary):
            RepeatView.isWorded(summary)
                ? summary : String(localized: "Repeats on a custom schedule")
        case .rule(let rule): rule.summary(start: start, in: context)
        }
    }

    /// Each wording once; two alerts can read the same on an all-day event.
    private var alerts: [String] {
        var seen = Set<String>()
        return detail.effectiveAlerts
            .map { $0.description(isAllDay: isAllDay, in: context) }
            .filter { seen.insert($0).inserted }
    }

    private var kindSettings: [String] {
        guard let details = more?.details else { return [] }
        return KindSettings(details).summary(of: detail.eventType)
    }

    private var status: [String] {
        var notes: [String] = []
        switch detail.status {
        case .confirmed: break
        case .tentative: notes.append(String(localized: "Tentative"))
        case .cancelled: notes.append(String(localized: "Canceled"))
        }
        if detail.availability == .free { notes.append(String(localized: "Shown as free")) }
        if detail.visibility == .private || detail.visibility == .confidential {
            notes.append(String(localized: "Private"))
        }
        return notes
    }
}

/// Stands in for `DetailRows` while the details load, with a line for each thing the
/// calendar knows is coming, or says that they couldn't be loaded.
struct DetailPlaceholder: View {
    let occurrence: OccurrenceView
    let calendar: CalendarView?
    let failure: String?

    var body: some View {
        if let calendar { CalendarLine(name: calendar.name, color: calendar.color) }
        if let location = occurrence.location, !location.isEmpty {
            DetailRow("Location", systemImage: "mappin.and.ellipse") { Text(location) }
        }
        ZStack(alignment: .topLeading) {
            VStack(alignment: .leading, spacing: Theme.Detail.rowSpacing) {
                ForEach(0..<pendingLines, id: \.self) { _ in
                    Text(verbatim: " ")
                }
            }
            .accessibilityHidden(true)
            // In the space kept for the details, so the popover stays as it is.
            if let failure {
                Text(failure)
                    .font(Theme.Typeface.note)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var pendingLines: Int {
        // Nearly every event has an alert, so there is always room for one.
        1 + (occurrence.isRecurring ? 1 : 0) + (occurrence.hasConference ? 1 : 0)
            + (occurrence.hasGuests ? 3 : 0) + (occurrence.hasNotes ? 1 : 0)
    }
}

/// One line of details behind a symbol. The label is for VoiceOver and the pointer.
struct DetailRow<Icon: View, Content: View>: View {
    @ScaledMetric(relativeTo: .body) private var iconColumn = Theme.Detail.iconColumn

    let label: LocalizedStringKey
    @ViewBuilder let icon: Icon
    @ViewBuilder let content: Content

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.m) {
            icon
                .foregroundStyle(.secondary)
                .frame(width: iconColumn)
                .help(label)
                .accessibilityHidden(true)
            content
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
    }
}

extension DetailRow where Icon == Image {
    init(
        _ label: LocalizedStringKey, systemImage: String, @ViewBuilder content: () -> Content
    ) {
        self.label = label
        icon = Image(systemName: systemImage)
        self.content = content()
    }
}

private struct CalendarLine: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast

    let name: String
    let color: String

    var body: some View {
        DetailRow(label: "Calendar") {
            CalendarSwatchMark(color: EventPalette(hex: color, scheme, contrast).mark.color)
        } content: {
            Text(name)
        }
    }
}

private struct ConferenceLine: View {
    @Environment(\.openURL) private var openURL

    let url: URL
    let label: String?

    var body: some View {
        DetailRow("Video Call", systemImage: "video") {
            HStack {
                Text(label ?? WebLink.displayName(url))
                Spacer()
                Button("Join") { openURL(url) }
                    .formButtonStyle(small: true)
                    .help(url.absoluteString)
            }
        }
    }
}

private struct GuestRows: View {
    /// More than this many guests are behind a button.
    private static let limit = 8

    @State private var showsAll = false

    let guests: [AttendeeView]
    /// Not when the popover has buttons for it.
    let showsOwnReply: Bool

    var body: some View {
        DetailRow("Guests", systemImage: "person.2") {
            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                if showsOwnReply, let own { Text("Your reply: \(own.rsvp.label)") }
                ForEach(Array(shown.enumerated()), id: \.offset) { GuestLine(guest: $0.element) }
                if shown.count < sorted.count {
                    Button("Show All \(sorted.count) Guests") { showsAll = true }
                        .linkButtonStyle()
                }
            }
        }
    }

    private var own: AttendeeView? { guests.first(where: \.isSelf) }

    /// The organizer first and rooms last.
    private var sorted: [AttendeeView] {
        func rank(_ guest: AttendeeView) -> Int {
            guest.isOrganizer ? 0 : guest.isResource ? 2 : 1
        }
        return (0...2).flatMap { place in guests.filter { rank($0) == place } }
    }

    private var shown: ArraySlice<AttendeeView> {
        // A button that hides one guest would take the guest's own line.
        showsAll || sorted.count <= Self.limit + 1 ? sorted[...] : sorted.prefix(Self.limit)
    }
}

/// The person's own answer to an invitation.
private struct ReplyRow: View {
    let current: RsvpView
    let comment: String?
    let reply: (RsvpView) -> Void

    var body: some View {
        DetailRow("Your Reply", systemImage: "envelope") {
            VStack(alignment: .leading, spacing: Theme.Space.s) {
                Text(current == .needsAction ? "You haven’t replied" : "Your reply: \(current.label)")
                ControlRow {
                    ReplyButton("Accept", for: .accepted, current: current, reply: reply)
                    ReplyButton("Maybe", for: .tentative, current: current, reply: reply)
                    ReplyButton("Decline", for: .declined, current: current, reply: reply)
                }
                if let comment, !comment.isEmpty {
                    Text("“\(comment)”").foregroundStyle(.secondary)
                }
            }
        }
    }
}

private struct ReplyButton: View {
    let title: LocalizedStringKey
    let answer: RsvpView
    let current: RsvpView
    let reply: (RsvpView) -> Void

    init(
        _ title: LocalizedStringKey, for answer: RsvpView, current: RsvpView,
        reply: @escaping (RsvpView) -> Void
    ) {
        self.title = title
        self.answer = answer
        self.current = current
        self.reply = reply
    }

    var body: some View {
        Button {
            reply(answer)
        } label: {
            if answer == current {
                Label(title, systemImage: "checkmark")
            } else {
                Text(title)
            }
        }
        #if os(macOS)
            .formButtonStyle(small: true)
        #else
            .buttonStyle(.bordered)
        #endif
        .disabled(answer == current)
        .accessibilityAddTraits(answer == current ? .isSelected : [])
    }
}

extension AttendeeView {
    var displayName: String {
        [name, email].compactMap(\.self).first { !$0.isEmpty }
            ?? String(localized: "Unnamed guest")
    }
}

struct GuestLine: View {
    @ScaledMetric(relativeTo: .body) private var symbolWidth: CGFloat = 14

    let guest: AttendeeView
    var showsOptional = true

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.s) {
            Image(systemName: guest.isResource ? "door.left.hand.closed" : guest.rsvp.symbol)
                .foregroundStyle(guest.isResource ? .secondary : guest.rsvp.color)
                .frame(width: symbolWidth)
                .help(guest.rsvp.label)
                .accessibilityLabel(guest.rsvp.label)
            ControlRow {
                Text(guest.displayName)
                    .shortenedOnMac(.middle)
                    .help(guest.email ?? guest.displayName)
                if let role {
                    Text(role)
                        .font(Theme.Typeface.note)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .accessibilityElement(children: .combine)
    }

    private var role: LocalizedStringKey? {
        if guest.isOrganizer { return "Organizer" }
        return guest.isOptional && showsOptional ? "Optional" : nil
    }
}

extension RsvpView {
    fileprivate var label: LocalizedStringResource {
        switch self {
        case .needsAction: "Not answered"
        case .accepted: "Going"
        case .tentative: "Maybe"
        case .declined: "Not going"
        }
    }

    fileprivate var symbol: String {
        switch self {
        case .needsAction: "circle.dashed"
        case .accepted: "checkmark.circle.fill"
        case .tentative: "questionmark.circle.fill"
        case .declined: "xmark.circle.fill"
        }
    }

    fileprivate var color: Color {
        switch self {
        case .needsAction: .secondary
        case .accepted: .green
        case .tentative: .orange
        case .declined: .red
        }
    }
}
