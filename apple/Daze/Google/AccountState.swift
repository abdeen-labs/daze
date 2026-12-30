import DazeFFI
import Foundation

/// How an account is doing, as one line says it. The most pressing thing wins.
nonisolated enum AccountState: Equatable, Sendable {
    case needsSignIn
    case syncing
    /// Its list of calendars couldn't be read, for this reason.
    case failing(String)
    /// The account is fine, but this many of its calendars couldn't be synced.
    case someFailing(Int)
    /// Everything was synced at this time or later.
    case upToDate(Date)
    case notSyncedYet

    init(_ account: AccountView, statuses: [SyncStatusView], isSyncing: Bool) {
        // Calendars taken off the list on Google's site aren't synced.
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

/// What the person can do with a calendar itself, apart from its events. For Google that
/// depends on their role and on what they allowed Daze to do when signing in.
nonisolated struct CalendarRights: Equatable, Sendable {
    enum Removal: Equatable, Sendable {
        /// The calendar is gone, for everyone who has it.
        case delete
        /// It goes from the person's own list. Others keep it.
        case unsubscribe
    }

    enum Sharing: Equatable, Sendable {
        case unavailable
        /// They own the calendar but didn't let Daze manage sharing.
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
        // Others only change the name for themselves, which their list of calendars holds.
        let mayManage = !owns || account?.canManageCalendars != false
        canRename = can.editCalendar && mayManage
        removal = can.deleteCalendar && mayManage ? (owns ? .delete : .unsubscribe) : nil
        sharing =
            !can.sharing ? .unavailable : account?.canShare == false ? .needsPermission : .allowed
    }
}

nonisolated extension AccessRoleView {
    /// What someone with this role can do, for a menu.
    var label: LocalizedStringResource {
        switch self {
        case .freeBusy: "See only free and busy"
        case .reader: "See all event details"
        case .writerWithoutPrivate: "Change all but private events"
        case .writer: "Change events"
        case .owner: "Change events and sharing"
        }
    }

    /// The person's own role, in a word or two. Nil for a calendar that is theirs.
    var ownLabel: LocalizedStringResource? {
        switch self {
        case .freeBusy: "Free and busy only"
        case .reader: "View only"
        case .writerWithoutPrivate, .writer: "Shared with you"
        case .owner: nil
        }
    }
}
