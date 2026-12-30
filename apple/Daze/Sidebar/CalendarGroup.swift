import DazeFFI
import Foundation

/// The calendars of one account or kind, under one sidebar heading.
nonisolated struct CalendarGroup: Identifiable, Equatable, Sendable {
    let id: String
    let title: String
    var calendars: [CalendarView]
    /// The Google account these belong to.
    var accountID: String?

    /// Groups calendars while keeping the engine's order, both of the groups (by their first
    /// calendar) and inside each one.
    static func groups(of calendars: [CalendarView]) -> [CalendarGroup] {
        var groups: [CalendarGroup] = []
        for calendar in calendars {
            let id = "\(calendar.source)/\(calendar.accountName ?? "")"
            if let index = groups.firstIndex(where: { $0.id == id }) {
                groups[index].calendars.append(calendar)
            } else {
                groups.append(
                    CalendarGroup(id: id, title: title(for: calendar), calendars: [calendar]))
            }
        }
        return groups
    }

    /// What the sidebar shows: every Google account, even one whose calendars couldn't be
    /// listed yet, and no calendars that were taken off the list on Google's site.
    @MainActor static func sidebar(
        calendars: [CalendarView], google: GoogleAccounts
    ) -> [CalendarGroup] {
        var groups = groups(
            of: calendars.filter { google.status(ofCalendar: $0.id)?.isHidden != true })
        for index in groups.indices {
            groups[index].accountID = groups[index].calendars.first
                .flatMap { google.account(ofCalendar: $0.id)?.id }
        }
        let shown = Set(groups.compactMap(\.accountID))
        for account in google.accounts where !shown.contains(account.id) {
            groups.append(
                CalendarGroup(
                    id: "google-account/\(account.id)", title: account.displayName, calendars: [],
                    accountID: account.id))
        }
        return groups
    }

    private static func title(for calendar: CalendarView) -> String {
        switch calendar.source {
        // Not "On My Mac" or "On My iPhone": those are Apple Calendar's names for its own local
        // calendars, which Daze never shows.
        case .local: String(localized: "Daze")
        case .link: String(localized: "Subscribed")
        case .google: calendar.accountName ?? String(localized: "Google")
        case .iCloud: String(localized: "iCloud")
        }
    }
}
