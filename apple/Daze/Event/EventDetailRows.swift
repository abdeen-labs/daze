import DazeFFI
import SwiftUI

/// Everything on an event's card below the time, most important first. Empty things are left out.
struct DetailRows: View {
    let detail: EventDetail
    let more: EventMoreView?
    let occurrence: OccurrenceView
    let calendar: CalendarView?
    let context: DateContext
    let palette: EventPalette

    var body: some View {
        VStack(alignment: .leading, spacing: 11) {
            if detail.eventType != .default {
                DetailRow("Kind", icon: .tag) {
                    Text(detail.eventType.label)
                    ForEach(kindSettings, id: \.self) { Text($0).opacity(0.8) }
                }
            }
            if let repeats = detail.repeats(on: startDay, in: context) {
                DetailRow("Repeats", icon: .repeat) { Text(repeats) }
            }
            if let location = detail.location, !location.isEmpty {
                DetailRow("Location", icon: .pin) {
                    Text(WebLink.linked(location)).textSelection(.enabled)
                }
            }
            if detail.conference == nil, more?.isMeetingPending == true {
                DetailRow("Video call", icon: .video) { Text("Creating Google Meet link…") }
            }
            if let url = WebLink.url(detail.url), detail.url != detail.conference?.url {
                DetailRow("Link", icon: .link) {
                    Link(WebLink.displayName(url), destination: url)
                        .underline()
                        .help(url.absoluteString)
                }
            }
            if let organizer = detail.organizer,
                !detail.attendees.contains(where: \.isOrganizer), !organizer.isSelf
            {
                DetailRow("Organizer", icon: .person) {
                    Text("Organized by \(organizer.displayName)").help(organizer.email ?? "")
                }
            }
            if !detail.effectiveAlerts.isEmpty {
                DetailRow("Alerts", icon: .bell) {
                    ForEach(alerts, id: \.self) { Text($0) }
                }
            }
            if let calendar {
                DetailRow("Calendar", icon: .calendar) { Text(calendar.name) }
            }
            if !status.isEmpty {
                DetailRow("Status", icon: .info) {
                    Text(status.formatted(.list(type: .and, width: .narrow)))
                }
            }
            if let notes = detail.notes, !notes.isEmpty {
                DetailRow("Notes", icon: .notes) {
                    Text(WebLink.linked(notes)).textSelection(.enabled)
                }
            }
            let attachments = AttachmentLink.links(to: detail.attachments)
            if !attachments.isEmpty {
                DetailRow("Attachments", icon: .clip) {
                    ForEach(attachments) { attachment in
                        Link(attachment.name, destination: attachment.url)
                            .underline()
                            .help(attachment.url.absoluteString)
                    }
                }
            }
        }
        if !detail.attendees.isEmpty {
            GuestBox(guests: detail.attendees, comment: more?.replyComment, palette: palette)
        }
    }

    /// The date the repeat rule counts from, on the event's own clock.
    private var startDay: Day {
        switch detail.time {
        case .allDay(let start, _): Day(start)
        case .timed(let start, _, _, _): WallTime(start).day
        }
    }

    /// Each wording once; two alerts can read the same on an all-day event.
    private var alerts: [String] {
        var seen = Set<String>()
        return detail.effectiveAlerts
            .map { $0.description(isAllDay: occurrence.allDay != nil, in: context) }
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

nonisolated extension EventDetail {
    /// "Every Wednesday", or nil when it doesn't repeat.
    func repeats(on start: Day, in context: DateContext) -> String? {
        switch `repeat` {
        case .none:
            // An occurrence can know that it repeats without knowing the rule.
            isRecurring ? String(localized: "Part of a repeating event") : nil
        case .custom(_, let summary):
            RepeatView.isWorded(summary)
                ? summary : String(localized: "Repeats on a custom schedule")
        case .rule(let rule): rule.summary(start: start, in: context)
        }
    }
}

/// Stands in for `DetailRows` while the details load, with a line for each thing the
/// calendar knows is coming, or says that they couldn't be loaded.
struct DetailPlaceholder: View {
    let occurrence: OccurrenceView
    let calendar: CalendarView?
    let failure: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 11) {
            if let location = occurrence.location, !location.isEmpty {
                DetailRow("Location", icon: .pin) { Text(location) }
            }
            if let calendar {
                DetailRow("Calendar", icon: .calendar) { Text(calendar.name) }
            }
            if let failure {
                Text(failure).fixedSize(horizontal: false, vertical: true)
            } else {
                ForEach(0..<pendingLines, id: \.self) { _ in Text(verbatim: " ") }
                    .accessibilityHidden(true)
            }
        }
    }

    private var pendingLines: Int {
        // Nearly every event has an alert, so there is always room for one.
        1 + (occurrence.isRecurring ? 1 : 0) + (occurrence.hasConference ? 2 : 0)
            + (occurrence.hasGuests ? 4 : 0) + (occurrence.hasNotes ? 1 : 0)
    }
}

/// One line of details behind an icon. The label is for VoiceOver and the pointer.
struct DetailRow<Content: View>: View {
    let label: LocalizedStringKey
    let icon: DazeIcon
    let content: Content

    init(_ label: LocalizedStringKey, icon: DazeIcon, @ViewBuilder content: () -> Content) {
        self.label = label
        self.icon = icon
        self.content = content()
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 11) {
            Icon(icon).help(label).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) { content }
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
    }
}

/// Everyone invited, with their role or their reply at the end of the line.
private struct GuestBox: View {
    /// More than this many guests are behind a button.
    private static let limit = 6

    @State private var showsAll = false

    let guests: [AttendeeView]
    /// What the user wrote with their reply.
    let comment: String?
    let palette: EventPalette

    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            ForEach(Array(shown.enumerated()), id: \.offset) { GuestLine(guest: $0.element) }
            if shown.count < sorted.count {
                Button("Show all \(sorted.count) guests") { showsAll = true }
                    .buttonStyle(.plain)
                    .fontWeight(.bold)
            }
            if let comment, !comment.isEmpty { Text("“\(comment)”").opacity(0.8) }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.raised.color, in: .rect(cornerRadius: Theme.Radius.lane))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Guests")
    }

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

extension AttendeeView {
    var displayName: String {
        [name, email].compactMap(\.self).first { !$0.isEmpty }
            ?? String(localized: "Unnamed guest")
    }
}

struct GuestLine: View {
    let guest: AttendeeView

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.m) {
            Text(guest.displayName)
                .fontWeight(.semibold)
                .shortenedOnMac(.middle)
                .help(guest.email ?? guest.displayName)
            Spacer(minLength: 0)
            Text(role).opacity(0.78).fixedSize()
        }
        .accessibilityElement(children: .combine)
    }

    private var role: String {
        if guest.isOrganizer { return String(localized: "Organizer") }
        if guest.isResource {
            return guest.rsvp == .declined
                ? String(localized: "Not available", comment: "A room that declined.")
                : String(localized: "Room", comment: "A room that is booked for an event.")
        }
        let reply =
            guest.rsvp == .needsAction
            ? String(localized: "No reply") : String(localized: guest.rsvp.label)
        return guest.isOptional
            ? String(localized: "\(reply), optional", comment: "A guest's reply, for one whose attendance is optional.") : reply
    }
}

extension RsvpView {
    /// On the buttons that answer, and beside a guest who did.
    var label: LocalizedStringResource {
        switch self {
        case .needsAction: "No reply"
        case .accepted: "Going"
        case .tentative: "Maybe"
        case .declined: "Can’t go"
        }
    }
}
