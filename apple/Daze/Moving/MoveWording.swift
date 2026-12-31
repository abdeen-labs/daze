import DazeFFI
import Foundation

/// User-facing messages describing event moves and calendar merges.
nonisolated enum MoveWording {
    /// Describes side effects of moving an event, or nil if the move has no side effects.
    static func note(for effects: [MoveEffectView]) -> String? {
        let sentences = effects.map { String(localized: sentence(for: $0)) }
        return sentences.isEmpty ? nil : sentences.joined(separator: " ")
    }

    private static func sentence(for effect: MoveEffectView) -> LocalizedStringResource {
        switch effect {
        case .invitesAgain: "Guests receive a cancellation and a new invitation."
        case .cancelsForGuests: "Guests are removed and notified that the event is canceled."
        case .leavesInvitation: "Declines the invitation for the organizer and keeps a copy without guests."
        case .becomesOrdinary: "Converted to a standard event."
        case .losesColor: "Event color is removed."
        case .losesVisibility: "Visibility setting is removed."
        case .attachmentsInNotes: "Attachment links move to notes."
        }
    }

    /// Confirmation message describing a merge, including cross-account guest restrictions.
    static func warning(merging calendar: CalendarView, into destination: CalendarView?) -> String {
        guard let destination, !calendar.sharesAccount(with: destination) else {
            return String(
                localized:
                    "Moves all events from “\(calendar.name)”, then deletes it. This can’t be undone.")
        }
        return String(
            localized:
                "Moves events from “\(calendar.name)”, then deletes it. Events with guests aren’t moved, and the calendar is kept if any remain. This can’t be undone."
        )
    }

    static func progress(_ merge: MergeView, into name: String) -> String {
        merge.left == 0
            ? String(localized: "Moving events to “\(name)”.")
            : String(localized: "Moving events to “\(name)”. \(Int(merge.left)) remaining.")
    }

    /// Explains why a merge stopped with remaining events.
    static func explanation(_ stuck: StuckEventsView) -> String {
        var sentences: [String] = []
        if stuck.withOthers > 0 {
            sentences.append(
                stuck.withOthers == 1
                    ? String(
                        localized:
                            "1 event with guests stayed in this calendar to avoid canceling or declining it.")
                    : String(
                        localized:
                            "\(Int(stuck.withOthers)) events with guests stayed in this calendar to avoid canceling or declining them."))
        }
        if stuck.unsupported > 0 {
            sentences.append(
                stuck.unsupported == 1
                    ? String(localized: "1 event couldn’t be moved.")
                    : String(localized: "\(Int(stuck.unsupported)) events couldn’t be moved."))
        }
        return sentences.joined(separator: " ")
    }
}

nonisolated extension CalendarView {
    /// Whether both calendars belong to the same source and account, allowing lossless moves.
    func sharesAccount(with other: CalendarView) -> Bool {
        source == other.source && accountName == other.accountName
    }
}
