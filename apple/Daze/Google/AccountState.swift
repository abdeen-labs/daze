import DazeFFI
import Foundation

/// Single-line status summary for a Google account, prioritized by severity.
nonisolated enum AccountState: Equatable, Sendable {
    case needsSignIn
    case syncing
    /// The calendar list could not be loaded.
    case failing(String)
    /// The account synced, but this many calendars failed.
    case someFailing(Int)
    /// All synced calendars are current as of this time.
    case upToDate(Date)
    case notSyncedYet

    init(_ account: AccountView, statuses: [SyncStatusView], isSyncing: Bool) {
        // Calendars hidden on Google aren't synced.
        let synced = statuses.filter { !$0.isHidden }
        let failed = synced.count { $0.lastError != nil }
        if account.needsSignIn {
            self = .needsSignIn
        } else if isSyncing {
            self = .syncing
        } else if let error = account.lastError {
            self = .failing(error)
        } else if failed > 0 {
            self = .someFailing(failed)
        } else if let oldest = synced.compactMap(\.lastSyncedMs).min() {
            self = .upToDate(Date(ms: oldest))
        } else {
            self = .notSyncedYet
        }
    }

    var needsAttention: Bool {
        switch self {
        case .needsSignIn, .failing, .someFailing: true
        case .syncing, .upToDate, .notSyncedYet: false
        }
    }
}

nonisolated extension AccountView {
    var displayName: String { name ?? String(localized: "Google Account") }
}

/// Calendar-level actions available to the user, based on role and granted Google permissions.
nonisolated struct CalendarRights: Equatable, Sendable {
    enum Removal: Equatable, Sendable {
        /// Deletes the calendar for everyone.
        case delete
        /// Removes the calendar from the user's list without deleting it for others.
        case unsubscribe
    }

    enum Sharing: Equatable, Sendable {
        case unavailable
        /// User owns the calendar but hasn't granted sharing permission.
        case needsPermission
        case allowed
    }

    let canRename: Bool
    let canRecolor: Bool
    let removal: Removal?
    let sharing: Sharing

    init(_ calendar: CalendarView, status: SyncStatusView?, account: AccountView?) {
        let can = calendar.capabilities
        canRecolor = can.editCalendar
        guard calendar.source == .google else {
            canRename = can.editCalendar
            removal = can.deleteCalendar ? (calendar.source == .link ? .unsubscribe : .delete) : nil
            sharing = .unavailable
            return
        }
        let owns = status?.role == .owner
        // Non-owners only rename their own calendar list entry.
        let mayManage = !owns || account?.canManageCalendars != false
        canRename = can.editCalendar && mayManage
        removal = can.deleteCalendar && mayManage ? (owns ? .delete : .unsubscribe) : nil
        sharing =
            !can.sharing ? .unavailable : account?.canShare == false ? .needsPermission : .allowed
    }
}

nonisolated extension AccessRoleView {
    /// Permission description shown in role menus.
    var label: LocalizedStringResource {
        switch self {
        case .freeBusy: "See only free/busy"
        case .reader: "See all event details"
        case .writerWithoutPrivate: "Edit all except private events"
        case .writer: "Edit events"
        case .owner: "Edit events and sharing"
        }
    }

    /// Short role badge for non-owned calendars; nil for calendars the user owns.
    var ownLabel: LocalizedStringResource? {
        switch self {
        case .freeBusy: "Free/busy only"
        case .reader: "View only"
        case .writerWithoutPrivate, .writer: "Shared with you"
        case .owner: nil
        }
    }
}
