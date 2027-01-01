import DazeFFI
import SwiftUI

/// Detail metadata rows shown below the card header, omitting empty fields. Birthdays also omit
/// redundant defaults: event kind, yearly recurrence, and free availability.
struct DetailRows: View {
    let detail: EventDetail
    let more: EventMoreView?
    let occurrence: OccurrenceView
    let calendar: CalendarView?
    let context: DateContext
    let palette: EventPalette

    var body: some View {
        VStack(alignment: .leading, spacing: 11) {
            // Birthdays already show a gift icon, and Google also classifies anniversaries as birthdays.
            if detail.eventType != .default, detail.eventType != .birthday {
                DetailRow("Kind", icon: .tag) {
                    Text(detail.eventType.label)
                    ForEach(kindSettings, id: \.self) { Text($0).opacity(0.8) }
                }
            }
            if !occurrence.isBirthday, let repeats = detail.repeats(on: startDay, in: context) {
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
            if let source = detail.mirroredFrom {
                DetailRow("Mirrored", icon: .copy) { Text("Mirrored from \(source)") }
            }
            if !status.isEmpty, !occurrence.isBirthday {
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
                        Link(destination: attachment.url) {
                            Text(attachment.name).underline().multilineTextAlignment(.leading)
                        }
                        .help(attachment.url.absoluteString)
                    }
                }
            }
        }
        if !detail.attendees.isEmpty {
            GuestBox(guests: detail.attendees, comment: more?.replyComment, palette: palette)
        }
    }

    /// Start date in the event's own time zone, used to format the recurrence summary.
    private var startDay: Day {
        switch detail.time {
        case .allDay(let start, _): Day(start)
        case .timed(let start, _, _, _): WallTime(start).day
        }
    }

    /// Deduplicated alert descriptions (distinct all-day alerts can format identically).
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
    /// Human-readable recurrence summary (e.g., "Every Wednesday"), or nil if non-recurring.
    func repeats(on start: Day, in context: DateContext) -> String? {
        switch `repeat` {
        case .none:
            // Fallback when the occurrence is recurring but no rule metadata is present.
            isRecurring ? String(localized: "Part of a repeating event") : nil
        case .custom, .rule: `repeat`.wording(from: start, in: context)
        }
    }
}

/// Loading placeholder matching the expected height of `DetailRows`, or displaying a load error.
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
        // Reserve at least one line for alerts, plus lines for known metadata flags.
        1 + (occurrence.isRecurring && !occurrence.isBirthday ? 1 : 0) + (occurrence.hasConference ? 2 : 0)
            + (occurrence.hasGuests ? 4 : 0) + (occurrence.hasNotes ? 1 : 0)
    }
}

/// Icon-prefixed metadata row with tooltip and VoiceOver label.
struct DetailRow<Content: View>: View {
    let label: LocalizedStringKey
    let icon: DazeIcon
    let iconWidth: CGFloat?
    let content: Content

    /// `iconWidth` widens the icon column to align row content with the title above.
    init(
        _ label: LocalizedStringKey, icon: DazeIcon, iconWidth: CGFloat? = nil,
        @ViewBuilder content: () -> Content
    ) {
        self.label = label
        self.icon = icon
        self.iconWidth = iconWidth
        self.content = content()
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 11) {
            Icon(icon).frame(minWidth: iconWidth).help(label).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) { content }
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
    }
}

/// Attendee list box showing roles, RSVP statuses, and optional reply comment.
private struct GuestBox: View {
    /// Maximum guests shown before collapsing behind "Show all".
    private static let limit = 6

    @State private var showsAll = false

    let guests: [AttendeeView]
    /// Optional RSVP comment written by the user.
    let comment: String?
    let palette: EventPalette

    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            ForEach(Array(shown.enumerated()), id: \.offset) { GuestLine(guest: $0.element) }
            if shown.count < sorted.count {
                Button("Show all \(sorted.count) guests") {
                    Theme.Motion.run { showsAll = true }
                }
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

    /// Attendees sorted with organizer first, people next, and rooms last.
    private var sorted: [AttendeeView] {
        func rank(_ guest: AttendeeView) -> Int {
            guest.isOrganizer ? 0 : guest.isResource ? 2 : 1
        }
        return (0...2).flatMap { place in guests.filter { rank($0) == place } }
    }

    private var shown: ArraySlice<AttendeeView> {
        // Don't collapse a single remaining guest behind a button that takes the same vertical space.
        showsAll || sorted.count <= Self.limit + 1 ? sorted[...] : sorted.prefix(Self.limit)
    }
}

extension AttendeeView {
    var displayName: String {
        [name, email].compactMap(\.self).first { !$0.isEmpty }
            ?? String(localized: "Unnamed guest")
    }
}

/// A guest's name with the role or reply beside it, or below it at accessibility text sizes.
struct GuestLine: View {
    @Environment(\.dynamicTypeSize) private var typeSize

    let guest: AttendeeView

    var body: some View {
        Group {
            if typeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 0) {
                    name
                    status
                }
            } else {
                HStack(alignment: .firstTextBaseline, spacing: Theme.Space.m) {
                    name
                    Spacer(minLength: 0)
                    status.fixedSize()
                }
            }
        }
        .accessibilityElement(children: .combine)
    }

    private var name: some View {
        Text(guest.displayName)
            .fontWeight(.semibold)
            .shortenedOnMac(.middle)
            .help(guest.email ?? guest.displayName)
    }

    private var status: some View { Text(role).opacity(0.78) }

    private var role: String {
        if guest.isOrganizer { return String(localized: "Organizer") }
        if guest.isResource {
            return guest.rsvp == .declined
                ? String(localized: "Not available", comment: "Conference room that declined the booking.")
                : String(localized: "Room", comment: "Conference room booked for the event.")
        }
        let reply =
            guest.rsvp == .needsAction
            ? String(localized: "No reply") : String(localized: guest.rsvp.label)
        return guest.isOptional
            ? String(localized: "\(reply), optional", comment: "Attendance reply for an optional guest.") : reply
    }
}

extension RsvpView {
    /// Display label for RSVP buttons and attendee status.
    var label: LocalizedStringResource {
        switch self {
        case .needsAction: "No reply"
        case .accepted: "Going"
        case .tentative: "Maybe"
        case .declined: "Can’t go"
        }
    }
}
