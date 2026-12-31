import DazeFFI
import Foundation

/// User-facing strings for mirroring rule status and source confirmation.
nonisolated struct MirroringWording {
    /// Formatted status line for a mirroring rule.
    struct Status: Equatable {
        let text: String
        /// True when the status represents a warning or actionable problem.
        var isWarning = false
    }

    /// Details and warnings displayed when confirming a candidate source calendar.
    struct Question: Equatable {
        /// Calendar metadata summary (account name, read-only, subscribed).
        let facts: String?
        /// Explanation of what confirming this calendar will do.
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
            comment: "Mirroring rule route from source calendar to destination calendar.")
    }

    /// Builds confirmation copy for a candidate source calendar. EventKit does not expose sharing
    /// metadata, so shared-calendar origin is omitted.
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
                    "“\(title(of: rule))” will copy events from this calendar to “\(rule.destination.name)”."
            ),
            warnings: warnings)
    }

    func status(of rule: MirroringRuleView, now: Date) -> Status {
        guard rule.enabled else {
            return Status(text: String(localized: "Off. Existing copies aren’t updated."))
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
        // Relative formatting renders "in 0 seconds" for timestamps less than a minute old.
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
                text: String(localized: "Waiting for “\(calendar)” (not on this device)."))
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
                text: String(localized: "Waiting for “\(calendar)” (refresh failed)."),
                isWarning: true)
        case .readOnly(let calendar):
            Status(
                text: String(localized: "“\(calendar)” is read-only."),
                isWarning: true)
        case .duplicate:
            Status(
                text: String(localized: "Another rule already copies between these calendars."),
                isWarning: true)
        case .unconfirmed(let calendar, _):
            Status(
                text: String(
                    localized:
                        "Added on another device. Confirm “\(calendar)” as the source calendar."
                ),
                isWarning: true)
        }
    }
}
