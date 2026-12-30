import DazeFFI
import Foundation

/// User-facing error title and message. Engine error strings stay in logs.
nonisolated struct UserNotice: Equatable, Sendable {
    let title: String
    let message: String
}

/// Operation that failed; determines the notice title.
nonisolated enum EngineActivity: Sendable {
    case openDatabase, loadEvents, openEvent, createEvent, saveEvent, deleteEvent
    case changeCalendar, deleteCalendar, refreshCalendar, subscribe, changeAlerts, changeSettings
    case loadSettings
    case showAlerts, answerAlert, joinCall
    case signIn, signOut, addGoogleCalendar, loadSharing, changeSharing, settleProblem, reply
    case createAccount, recoverAccount, joinAccount, addPhone, addMac, loadDevices, confirmDevices
    case renameDevice, removeDevice, abandonRemoval, makeRecoveryKey, replaceRecoveryKey
    case leaveAccount, deleteAccount, forgetAccount
    case loadReminders, openReminder, createReminder, saveReminder, completeReminder
    case deleteReminder, changeReminderSettings
    case addAssistant, changeAssistants
    case changeMirroring

    fileprivate var failureTitle: String {
        switch self {
        case .openDatabase: String(localized: "Couldn’t open calendars")
        case .loadEvents: String(localized: "Couldn’t load events")
        case .openEvent: String(localized: "Couldn’t open event")
        case .createEvent: String(localized: "Couldn’t create event")
        case .saveEvent: String(localized: "Couldn’t save changes")
        case .deleteEvent: String(localized: "Couldn’t delete event")
        case .changeCalendar: String(localized: "Couldn’t update calendar")
        case .deleteCalendar: String(localized: "Couldn’t delete calendar")
        case .refreshCalendar: String(localized: "Couldn’t refresh calendar")
        case .subscribe: String(localized: "Couldn’t add subscription")
        case .changeAlerts: String(localized: "Couldn’t update alert settings")
        case .changeSettings: String(localized: "Couldn’t save settings")
        case .loadSettings: String(localized: "Couldn’t load settings")
        case .showAlerts: String(localized: "Couldn’t show alert")
        case .answerAlert: String(localized: "Couldn’t update alert")
        case .joinCall: String(localized: "Couldn’t join call")
        case .signIn: String(localized: "Couldn’t sign in")
        case .signOut: String(localized: "Couldn’t sign out")
        case .addGoogleCalendar: String(localized: "Couldn’t create calendar")
        case .loadSharing: String(localized: "Couldn’t load sharing")
        case .changeSharing: String(localized: "Couldn’t update sharing")
        case .settleProblem: String(localized: "Couldn’t resolve sync issue")
        case .reply: String(localized: "Couldn’t save reply")
        case .createAccount: String(localized: "Couldn’t create account")
        case .recoverAccount: String(localized: "Couldn’t recover account")
        case .joinAccount: String(localized: "Couldn’t join account")
        case .addPhone: String(localized: "Couldn’t add iPhone")
        case .addMac: String(localized: "Couldn’t add Mac")
        case .loadDevices: String(localized: "Couldn’t load devices")
        case .confirmDevices: String(localized: "Couldn’t confirm devices")
        case .renameDevice: String(localized: "Couldn’t rename device")
        case .removeDevice: String(localized: "Couldn’t remove device")
        case .abandonRemoval: String(localized: "Couldn’t cancel removal")
        case .makeRecoveryKey: String(localized: "Couldn’t create recovery key")
        case .replaceRecoveryKey: String(localized: "Couldn’t replace recovery key")
        case .leaveAccount: String(localized: "Couldn’t leave account")
        case .deleteAccount: String(localized: "Couldn’t delete account")
        case .forgetAccount: String(localized: "Couldn’t forget account")
        case .loadReminders: String(localized: "Couldn’t load reminders")
        case .openReminder: String(localized: "Couldn’t open reminder")
        case .createReminder: String(localized: "Couldn’t create reminder")
        case .saveReminder: String(localized: "Couldn’t save reminder")
        case .completeReminder: String(localized: "Couldn’t update reminder")
        case .deleteReminder: String(localized: "Couldn’t delete reminder")
        case .changeReminderSettings: String(localized: "Couldn’t update reminder settings")
        case .addAssistant: String(localized: "Couldn’t add assistant")
        case .changeAssistants: String(localized: "Couldn’t update assistants")
        case .changeMirroring: String(localized: "Couldn’t update mirroring")
        }
    }

    fileprivate var isAboutReminders: Bool {
        switch self {
        case .loadReminders, .openReminder, .createReminder, .saveReminder, .completeReminder,
            .deleteReminder, .changeReminderSettings:
            true
        default: false
        }
    }

    /// Whether this operation communicates with Google rather than a calendar subscription.
    fileprivate var isAboutGoogle: Bool {
        switch self {
        case .signIn, .signOut, .addGoogleCalendar, .loadSharing, .changeSharing, .settleProblem,
            .reply:
            true
        default: false
        }
    }
}

nonisolated extension UserNotice {
    init(_ error: any Error, during activity: EngineActivity) {
        title = activity.failureTitle
        message = Self.message(for: error, during: activity)
    }

    private static func message(for error: any Error, during activity: EngineActivity) -> String {
        if let error = error as? SyncError {
            return syncMessage(for: error, during: activity)
        }
        if activity.isAboutGoogle, let message = googleMessage(for: error, during: activity) {
            return message
        }
        if activity.isAboutReminders, let message = reminderMessage(for: error, during: activity) {
            return message
        }
        return switch error as? DazeError {
        case .NotFound:
            switch activity {
            case .createEvent:
                String(localized: "No default calendar is selected. Choose one in Settings or add a calendar.")
            case .openEvent, .saveEvent, .deleteEvent, .answerAlert:
                String(localized: "This event no longer exists. It may have been deleted or modified elsewhere.")
            case .changeAlerts:
                String(localized: "This alert rule or calendar no longer exists.")
            case .changeAssistants:
                String(localized: "This assistant or calendar no longer exists.")
            case .changeMirroring:
                String(localized: "This mirroring rule or calendar no longer exists.")
            default:
                String(localized: "This calendar no longer exists.")
            }
        case .ReadOnly:
            String(localized: "This calendar is read-only.")
        case .InvalidInput:
            switch activity {
            case .subscribe:
                String(localized: "Enter a valid calendar URL and try again.")
            case .createEvent, .saveEvent:
                String(localized: "Check the event’s dates, times, and repeat settings. Make sure it ends after it starts.")
            case .addAssistant:
                String(localized: "Daze can’t hold more assistants. Remove one you don’t use first.")
            default:
                String(localized: "Check your input and try again.")
            }
        case .Network:
            String(localized: "Couldn’t reach the calendar server. Check your internet connection and try again.")
        case .InvalidData:
            String(localized: "The server didn’t return a valid calendar file. Check the subscription URL.")
        case .Internal, nil:
            switch activity {
            case .openDatabase:
                String(localized: "Couldn’t read the calendar database. Try reopening Daze.")
            default:
                String(localized: "An unexpected error occurred. Try again, or reopen Daze.")
            }
        }
    }

    /// Returns a message about reminders, or nil to fall back to generic wording.
    private static func reminderMessage(
        for error: any Error, during activity: EngineActivity
    ) -> String? {
        switch error as? DazeError {
        case .NotFound:
            switch activity {
            case .createReminder:
                String(localized: "There is no list for new reminders. Add one in the Reminders app.")
            case .changeReminderSettings:
                String(localized: "This list no longer exists.")
            default:
                String(localized: "This reminder no longer exists. It may have been deleted or completed elsewhere.")
            }
        case .ReadOnly:
            String(localized: "This list is read-only, or Daze no longer has access to reminders.")
        case .InvalidInput:
            String(localized: "Check the reminder’s date and repeat settings.")
        case .Network, .InvalidData, .Internal, nil: nil
        }
    }

    private static func syncMessage(
        for error: SyncError, during activity: EngineActivity
    ) -> String {
        switch error {
        case .NoServer:
            String(localized: "Sync isn’t configured in this build.")
        case .NoAccount:
            String(localized: "This device isn’t signed in to a Sync account.")
        case .AlreadyInAccount:
            String(localized: "This device is already in a Sync account. Leave it first.")
        case .Offline:
            String(localized: "Couldn’t reach the sync server. Check your internet connection and try again.")
        case .Busy:
            String(localized: "The sync server is busy or another device is rotating account keys. Try again shortly.")
        case .SecretsUnavailable:
            String(localized: "The Keychain is locked. Unlock this device and try again.")
        case .InvalidInvite:
            String(localized: "Invalid invite code. Invite codes can only be used once.")
        case .RecoveryKeyFormat:
            String(localized: "Enter a complete recovery key (nine groups of four characters).")
        case .RecoveryKeyTypo:
            String(localized: "The recovery key contains a typo. Check it and try again.")
        case .RecoveryKeyUnknown:
            String(localized: "No account matches this recovery key. It may have been replaced or deleted.")
        case .RecoveryKeyMismatch:
            String(localized: "This doesn’t match the recovery key. Check it and try again.")
        case .NewRecoveryKeyNeeded:
            String(localized: "A new recovery key is required. Start again to generate one.")
        case .PairingExpired:
            String(localized: "This pairing code has expired. Codes are valid for five minutes.")
        case .WrongCode:
            String(localized: "Invalid pairing code. Check the code shown on the other device.")
        case .ClocksDisagree:
            String(localized: "The device clocks differ by more than a minute. Enable automatic date and time on both devices, then try again.")
        case .PairingCodeUsed:
            activity == .joinAccount
                ? String(localized: "This pairing code was already used by another device. On a device that’s already in the account, review your devices and remove any you don’t recognize.")
                : String(localized: "This pairing code was already used by another device. Review your devices and remove any you don’t recognize.")
        case .PairingNotGenuine:
            activity == .joinAccount
                ? String(localized: "The pairing response couldn’t be verified. On a device that’s already in the account, review your devices and remove any you don’t recognize.")
                : String(localized: "The pairing response couldn’t be verified. Review your devices and remove any you don’t recognize.")
        case .DeviceListNotTrusted:
            activity == .removeDevice
                ? String(localized: "This device can’t repair the device list. Try from another device, or forget the account and pair again.")
                : String(localized: "The device list couldn’t be verified. Repair it first.")
        case .DeviceListFull:
            String(localized: "This account has reached its device limit. Remove unused devices and try again.")
        case .OutOfAccount:
            String(localized: "This device was removed from the account. Forget the account and pair again.")
        case .UpdateNeeded:
            String(localized: "Another device uses a newer version of Daze. Update Daze and try again.")
        case .TooLarge:
            switch activity {
            case .createAccount, .recoverAccount, .joinAccount, .renameDevice:
                String(localized: "The device name is too long. Enter a shorter name.")
            default: String(localized: "This item is too large to sync.")
            }
        case .Engine, .Internal:
            String(localized: "A sync error occurred. Try again, or reopen Daze.")
        }
    }

    /// Returns a Google-specific error message, or nil to fall back to generic wording.
    private static func googleMessage(
        for error: any Error, during activity: EngineActivity
    ) -> String? {
        switch error as? DazeError {
        case .Network(let message):
            GoogleSentence.inNetworkError(message)
                ?? String(localized: "Couldn’t reach Google. Check your internet connection and try again.")
        case .ReadOnly:
            String(localized: "Google denied this change. Your calendar permissions may have changed.")
        case .NotFound:
            switch activity {
            case .settleProblem:
                String(localized: "This sync issue has already been resolved.")
            case .reply:
                String(localized: "This event no longer exists. It may have been deleted or modified elsewhere.")
            default:
                String(localized: "This item no longer exists on Google.")
            }
        case .InvalidInput, .InvalidData:
            switch activity {
            case .signIn: String(localized: "Google rejected the sign-in. Try again.")
            case .changeSharing:
                String(localized: "Couldn’t share the calendar with this address. Check it and try again.")
            case .reply: String(localized: "This invitation is no longer available.")
            default: String(localized: "Google rejected this change. Check your input and try again.")
            }
        case .Internal, nil: nil
        }
    }
}
