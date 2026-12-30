import DazeFFI
import Foundation

/// What the settings say about a mirroring rule.
nonisolated struct MirroringWording {
    /// How a rule is doing, in a sentence.
    struct Status: Equatable {
        let text: String
        /// Whether the user can or should do something about it.
        var isWarning = false
    }

    /// What to weigh before saying that a calendar is the one a rule copies from.
    struct Question: Equatable {
        /// What the system says about the calendar.
        let facts: String?
        /// What saying yes does, and why to look twice.
        let purpose: String
        let warnings: [String]
    }

    let locale: Locale

    static func title(of rule: MirroringRuleView) -> String {
        rule.name ?? route(from: rule.source.name, to: rule.destination.name)
    }

    /// "Work to Personal"
    static func route(from source: String, to destination: String) -> String {
        String(
            localized: "\(source) to \(destination)",
            comment: "A mirroring rule: the calendar it copies from and the one it copies to.")
    }

    /// The system doesn't say whether a calendar was shared or by whom, so neither does this.
    static func question(
        about candidate: MirroringCandidateView, for rule: MirroringRuleView
    ) -> Question {
        let facts = [
            candidate.accountName,
            candidate.isReadOnly ? String(localized: "read-only") : nil,
            candidate.isSubscribed ? String(localized: "subscribed") : nil,
        ].compactMap(\.self)
        var warnings: [String] = []
        if candidate.name != rule.source.name {
            warnings.append(
                String(
                    localized:
                        "The rule copies from “\(rule.source.name)”, but this calendar is named “\(candidate.name)”."
                ))
        }
        if let namesake = candidate.namesake {
            warnings.append(
                String(localized: "You have another iCloud calendar named “\(namesake)”."))
        }
        return Question(
            facts: facts.isEmpty ? nil : facts.joined(separator: ", "),
            purpose: String(
                localized:
                    "“\(title(of: rule))” will copy events from this calendar to “\(rule.destination.name)”. A calendar someone shared with you can have the same name, so check that it’s the right one."
            ),
            warnings: warnings)
    }

    func status(of rule: MirroringRuleView, now: Date) -> Status {
        guard rule.enabled else {
            return Status(text: String(localized: "Off. Copies made so far aren’t updated."))
        }
        let status = rule.status
        if let waiting = status.waiting { return Self.status(waiting: waiting) }
        if status.refused > 0 {
            let refused = AttributedString(
                localized: "^[\(status.refused) event](inflect: true) couldn’t be copied.")
            return Status(
                text: [String(refused.characters), status.problem].compactMap(\.self)
                    .joined(separator: " "),
                isWarning: true)
        }
        if let problem = status.problem { return Status(text: problem, isWarning: true) }
        if status.isWorking { return Status(text: String(localized: "Copying events…")) }
        guard let last = status.lastRunMs else {
            return Status(text: String(localized: "Not updated yet"))
        }
        // The style would say "in 0 seconds" for one that just ended.
        guard now.timeIntervalSince(Date(ms: last)) >= 60 else {
            return Status(text: String(localized: "Updated just now"))
        }
        let time = now.formatted(
            Date.AnchoredRelativeFormatStyle(
                anchor: Date(ms: last), presentation: .named, locale: locale))
        return Status(text: String(localized: "Updated \(time)"))
    }

    private static func status(waiting: MirroringWaitView) -> Status {
        switch waiting {
        case .missing(let calendar):
            Status(
                text: String(localized: "Waiting for “\(calendar)”, which isn’t on this device."))
        case .stale(let calendar):
            Status(text: String(localized: "Waiting for “\(calendar)” to refresh."))
        case .noAccess(let calendar):
            Status(
                text: String(
                    localized: "Waiting for “\(calendar)”. Daze has no access to iCloud calendars."),
                isWarning: true)
        case .signIn(let calendar):
            Status(
                text: String(
                    localized: "Waiting for “\(calendar)”. Sign in to its Google account again."),
                isWarning: true)
        case .failed(let calendar):
            Status(
                text: String(localized: "Waiting for “\(calendar)”, which couldn’t be refreshed."),
                isWarning: true)
        case .readOnly(let calendar):
            Status(
                text: String(localized: "“\(calendar)” doesn’t accept events anymore."),
                isWarning: true)
        case .duplicate:
            Status(
                text: String(localized: "Another rule already copies between these calendars."),
                isWarning: true)
        case .unconfirmed(let calendar, _):
            Status(
                text: String(
                    localized:
                        "This rule was added on another device. Is “\(calendar)” the calendar it copies from?"
                ),
                isWarning: true)
        }
    }
}
