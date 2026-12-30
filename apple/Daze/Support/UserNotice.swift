import DazeFFI
import Foundation

/// A failure in words for the person using the app. This file is the only place engine
/// errors turn into wording; the engine's own messages are for logs.
nonisolated struct UserNotice: Equatable, Sendable {
    let title: String
    let message: String
}

/// What the app was doing when a call failed. It picks the notice's title.
nonisolated enum EngineActivity: Sendable {
    case openDatabase, loadEvents, openEvent, createEvent, saveEvent, deleteEvent
    case changeCalendar, deleteCalendar, refreshCalendar, subscribe, changeAlerts, changeSettings
    case loadSettings
    case showAlerts, answerAlert
    case signIn, signOut, addGoogleCalendar, loadSharing, changeSharing, settleProblem, reply
    case createAccount, recoverAccount, joinAccount, addPhone, addMac, loadDevices, confirmDevices
    case renameDevice, removeDevice, abandonRemoval, makeRecoveryKey, replaceRecoveryKey
    case leaveAccount, deleteAccount, forgetAccount

    fileprivate var failureTitle: String {
        switch self {
        case .openDatabase: String(localized: "Your Calendars Couldn’t Be Opened")
        case .loadEvents: String(localized: "Your Events Couldn’t Be Loaded")
        case .openEvent: String(localized: "This Event Couldn’t Be Opened")
        case .createEvent: String(localized: "The New Event Couldn’t Be Created")
        case .saveEvent: String(localized: "Your Changes Weren’t Saved")
        case .deleteEvent: String(localized: "The Event Wasn’t Deleted")
        case .changeCalendar: String(localized: "The Calendar Wasn’t Changed")
        case .deleteCalendar: String(localized: "The Calendar Wasn’t Deleted")
        case .refreshCalendar: String(localized: "The Calendar Couldn’t Be Refreshed")
        case .subscribe: String(localized: "The Subscription Couldn’t Be Added")
        case .changeAlerts: String(localized: "Your Alert Settings Weren’t Changed")
        case .changeSettings: String(localized: "Your Settings Weren’t Changed")
        case .loadSettings: String(localized: "Your Settings Couldn’t Be Loaded")
        case .showAlerts: String(localized: "An Alert Couldn’t Be Shown")
        case .answerAlert: String(localized: "An Alert Couldn’t Be Snoozed or Dismissed")
        case .signIn: String(localized: "You Couldn’t Be Signed In")
        case .signOut: String(localized: "You Weren’t Signed Out")
        case .addGoogleCalendar: String(localized: "The Calendar Wasn’t Created")
        case .loadSharing: String(localized: "The Sharing List Couldn’t Be Loaded")
        case .changeSharing: String(localized: "Sharing Wasn’t Changed")
        case .settleProblem: String(localized: "The Change Couldn’t Be Settled")
        case .reply: String(localized: "Your Reply Wasn’t Saved")
        case .createAccount: String(localized: "The Account Wasn’t Created")
        case .recoverAccount: String(localized: "The Account Couldn’t Be Recovered")
        case .joinAccount: String(localized: "This Device Couldn’t Join the Account")
        case .addPhone: String(localized: "The iPhone Couldn’t Be Added")
        case .addMac: String(localized: "The Mac Couldn’t Be Added")
        case .loadDevices: String(localized: "Your Devices Couldn’t Be Loaded")
        case .confirmDevices: String(localized: "Your Devices Weren’t Confirmed")
        case .renameDevice: String(localized: "The Device Wasn’t Renamed")
        case .removeDevice: String(localized: "The Removal Didn’t Go Through")
        case .abandonRemoval: String(localized: "The Removal Wasn’t Dropped")
        case .makeRecoveryKey: String(localized: "There’s No New Recovery Key")
        case .replaceRecoveryKey: String(localized: "The Recovery Key Wasn’t Replaced")
        case .leaveAccount: String(localized: "This Device Didn’t Leave the Account")
        case .deleteAccount: String(localized: "The Account Wasn’t Deleted")
        case .forgetAccount: String(localized: "The Account Wasn’t Forgotten")
        }
    }

    /// The other side of the call is Google rather than a calendar feed.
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
        return switch error as? DazeError {
        case .NotFound:
            switch activity {
            case .createEvent:
                String(localized: "There’s no default calendar for new events. Choose one in Settings, or add a calendar, then try again.")
            case .openEvent, .saveEvent, .deleteEvent, .answerAlert:
                String(localized: "This event no longer exists. It may have been deleted or changed somewhere else.")
            case .changeAlerts:
                String(localized: "This rule or calendar no longer exists.")
            default:
                String(localized: "This calendar no longer exists.")
            }
        case .ReadOnly:
            String(localized: "This calendar is read-only, so its events can’t be changed in Daze.")
        case .InvalidInput:
            switch activity {
            case .subscribe:
                String(localized: "The address isn’t a valid calendar link. Check it and try again.")
            case .createEvent, .saveEvent:
                String(localized: "The event’s dates, times or repeat settings don’t work together. Check that it ends after it starts.")
            default:
                String(localized: "One of the values can’t be used. Check what you entered and try again.")
            }
        case .Network:
            String(localized: "The calendar’s server couldn’t be reached. Check your internet connection and try again.")
        case .InvalidData:
            String(localized: "The server’s answer isn’t a calendar. Check that the link points to a calendar file.")
        case .Internal, nil:
            switch activity {
            case .openDatabase:
                String(localized: "Daze can’t read the file that holds your calendars. Try again, or quit and reopen Daze.")
            default:
                String(localized: "Something went wrong in Daze. Try again, and if it keeps happening, quit and reopen Daze.")
            }
        }
    }

    private static func syncMessage(
        for error: SyncError, during activity: EngineActivity
    ) -> String {
        switch error {
        case .NoServer:
            String(localized: "This copy of Daze was built without a sync server.")
        case .NoAccount:
            String(localized: "This device isn’t in an account.")
        case .AlreadyInAccount:
            String(localized: "This device is in an account already. Leave that one first.")
        case .Offline:
            String(localized: "The sync server couldn’t be reached. Check your internet connection and try again.")
        case .Busy:
            String(localized: "The sync server is busy, or another of your devices is replacing the account’s keys. Try again in a few minutes.")
        case .SecretsUnavailable:
            String(localized: "The Keychain, where Daze keeps the account’s keys, is locked. Unlock this device and try again. Nothing is lost.")
        case .InvalidInvite:
            String(localized: "The sync server needs an invite code, and didn’t accept this one. Each works only once.")
        case .RecoveryKeyFormat:
            String(localized: "This isn’t a whole recovery key. It has nine groups of four letters and digits.")
        case .RecoveryKeyTypo:
            String(localized: "There’s a typo in the recovery key. Compare it with what you wrote down.")
        case .RecoveryKeyUnknown:
            String(localized: "No account has this recovery key. You may have replaced it with a newer one, or deleted its account.")
        case .RecoveryKeyMismatch:
            String(localized: "This isn’t what the recovery key says. Check what you wrote down, or look at the key again.")
        case .NewRecoveryKeyNeeded:
            String(localized: "This needs a new recovery key. Start again to write one down.")
        case .PairingExpired:
            String(localized: "The code has expired. Codes work once, for five minutes.")
        case .WrongCode:
            String(localized: "This device can’t use that code. Make sure it’s the one Daze shows on the other device.")
        case .ClocksDisagree:
            String(localized: "The clocks of the two devices are more than a minute apart. Set both to the automatic time, then try again.")
        case .PairingCodeUsed:
            activity == .joinAccount
                ? String(localized: "Another device used this code first. If that wasn’t you, someone else may have seen it. On a device that’s already in the account, look at the devices and remove any you don’t know.")
                : String(localized: "Another device used this code first. If that wasn’t you, someone else may have seen it. Look at your devices and remove any you don’t know.")
        case .PairingNotGenuine:
            activity == .joinAccount
                ? String(localized: "The answer came from a device that hasn’t seen this code. Someone may be trying to get between your devices. Nothing was shared. On a device that’s already in the account, look at the devices and remove any you don’t know.")
                : String(localized: "The answer came from a device that hasn’t seen this code. Someone may be trying to get into your account. Nothing was shared. Look at your devices and remove any you don’t know.")
        case .DeviceListNotTrusted:
            activity == .removeDevice
                ? String(localized: "This device can’t repair the device list. Try it on another of your devices. If you have none, forget the account here and pair this device again.")
                : String(localized: "The server’s list of your devices can’t be trusted. Repair it first.")
        case .DeviceListFull:
            String(localized: "The account’s list of devices is full. Remove devices you no longer use, then try again.")
        case .OutOfAccount:
            String(localized: "This device isn’t in the account anymore. Forget the account here, then pair it again. Everything on it stays.")
        case .UpdateNeeded:
            String(localized: "Another of your devices has a newer version of Daze. Update this one, then try again.")
        case .TooLarge:
            switch activity {
            case .createAccount, .recoverAccount, .joinAccount, .renameDevice:
                String(localized: "The device’s name is too long. Choose a shorter one.")
            default: String(localized: "This is too large to sync.")
            }
        case .Engine, .Internal:
            String(localized: "Something went wrong in Daze or on the sync server. Try again, and if it keeps happening, quit and reopen Daze.")
        }
    }

    /// Nil for what isn't particular to Google.
    private static func googleMessage(
        for error: any Error, during activity: EngineActivity
    ) -> String? {
        switch error as? DazeError {
        case .Network(let message):
            GoogleSentence.inNetworkError(message)
                ?? String(localized: "Google couldn’t be reached. Check your internet connection and try again.")
        case .ReadOnly:
            String(localized: "Google didn’t allow this. The calendar’s owner may have changed what you can do with it.")
        case .NotFound:
            switch activity {
            case .settleProblem:
                String(localized: "This change was settled in the meantime. Nothing else is needed.")
            case .reply:
                String(localized: "This event no longer exists. It may have been deleted or changed somewhere else.")
            default:
                String(localized: "This is no longer on Google. It may have been changed somewhere else.")
            }
        case .InvalidInput, .InvalidData:
            switch activity {
            case .signIn: String(localized: "Google didn’t accept the sign-in. Start again.")
            case .changeSharing:
                String(localized: "Google couldn’t share the calendar with this address. Check it and try again.")
            case .reply: String(localized: "There’s no invitation to reply to any more.")
            default: String(localized: "Google couldn’t use this change. Check what you entered and try again.")
            }
        case .Internal, nil: nil
        }
    }
}
