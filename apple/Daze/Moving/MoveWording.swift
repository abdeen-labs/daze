import DazeFFI
import Foundation

/// What to tell the user about moving events and merging calendars.
nonisolated enum MoveWording {
    /// What changes about an event besides its calendar, or nil if nothing does.
    static func note(for effects: [MoveEffectView]) -> String? {
        let sentences = effects.map { String(localized: sentence(for: $0)) }
        return sentences.isEmpty ? nil : sentences.joined(separator: " ")
    }

    private static func sentence(for effect: MoveEffectView) -> LocalizedStringResource {
        switch effect {
        case .invitesAgain: "Guests get a cancellation and a new invitation."
        case .cancelsForGuests: "Guests are removed and told the event is canceled."
        case .leavesInvitation: "The organizer sees that you declined. You keep a copy without guests."
        case .becomesOrdinary: "It becomes an ordinary event."
        case .losesColor: "Its color is lost."
        case .losesVisibility: "Its visibility setting is lost."
        case .attachmentsInNotes: "Links to its attachments move to the notes."
        }
    }

    /// What merging does, including what it can't do between accounts.
    static func warning(merging calendar: CalendarView, into destination: CalendarView?) -> String {
        guard let destination, !calendar.sharesAccount(with: destination) else {
            return String(
                localized:
                    "Moves all its events, then deletes “\(calendar.name)”. This can’t be undone.")
        }
        return String(
            localized:
                "Moves its events, then deletes “\(calendar.name)”. If it has events with other people, they stay and it isn’t deleted. This can’t be undone."
        )
    }

    static func progress(_ merge: MergeView, into name: String) -> String {
        merge.left == 0
            ? String(localized: "Moving events to “\(name)”.")
            : String(localized: "Moving events to “\(name)”. \(Int(merge.left)) left.")
    }

    /// Why a merge stopped before the calendar was empty.
    static func explanation(_ stuck: StuckEventsView) -> String {
        var sentences: [String] = []
        if stuck.withOthers > 0 {
            sentences.append(
                stuck.withOthers == 1
                    ? String(
                        localized:
                            "1 event with other people stayed here, because moving it would cancel or decline it.")
                    : String(
                        localized:
                            "\(Int(stuck.withOthers)) events with other people stayed here, because moving them would cancel or decline them."))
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
    /// Whether an event can move between the two as it is, guests included.
    func sharesAccount(with other: CalendarView) -> Bool {
        source == other.source && accountName == other.accountName
    }
}
