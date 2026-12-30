import DazeFFI
import Foundation

/// What resolves something that needs the person.
nonisolated enum SyncRemedy: Hashable, Sendable {
    /// A removal of no device, which also repairs the device list.
    case repairList
    /// The same removal, where the point is new keys.
    case replaceKeys
    /// A removal of the devices that left.
    case removeLeftDevice
    case planRemovalAgain
    case abandonRemoval
    case forgetAccount
    case confirmDevices
    case showCalendars

    var label: LocalizedStringResource {
        switch self {
        case .repairList: "Repair Device List…"
        case .replaceKeys: "Replace Keys…"
        case .removeLeftDevice: "Remove Device…"
        case .planRemovalAgain: "Review Removal…"
        case .abandonRemoval: "Drop Removal"
        case .forgetAccount: "Forget Account Here…"
        case .confirmDevices: "I Know These Devices"
        case .showCalendars: "Show Calendars"
        }
    }
}

/// Something about the account that the person has to know or do, in words.
nonisolated struct SyncAttentionNotice: Equatable, Sendable {
    let title: String
    let message: String
    /// The one that resolves it first. Empty when nothing in Daze does.
    let remedies: [SyncRemedy]

    /// `duringAlarm` is whether the device list is in doubt too, and `knowsRemoval` whether it
    /// can be told which devices a removal that got stuck was about.
    init(_ attention: SyncAttention, duringAlarm: Bool = false, knowsRemoval: Bool = false) {
        switch attention {
        case .deviceListAlarm:
            title = String(localized: "The Device List Can’t Be Trusted")
            message = String(
                localized:
                    "The server sent a list of your devices that doesn’t follow from the one this device trusts. Someone may have tampered with it. Daze goes by the list it trusts. A repair replaces the account’s keys, needs a new recovery key, and may lock out devices you added recently, which you can pair again."
            )
            // The list may be in order again by now. Then knowing every device settles it.
            remedies = [.repairList, .confirmDevices]
        case .unlistedDevices:
            title = String(localized: "The Server Lets In a Device You Didn’t Approve")
            message =
                duringAlarm
                ? String(
                    localized:
                        "It may be your own: devices added recently can be missing from the list this device trusts. If you added one lately, check it first. If you don’t know it, remove it from the list below."
                )
                : String(
                    localized:
                        "None of your devices approved it. A device that is just joining with your recovery key shows up here for a few seconds. If it stays, remove it from the list below."
                )
            remedies = []
        case .recoveryKeyExposed:
            title = String(localized: "Someone Else Used Your Recovery Key")
            message = String(
                localized:
                    "A device that isn’t in your account got in with it. Replace the account’s keys and write down a new recovery key, so that it can’t come back."
            )
            remedies = [.replaceKeys]
        case .removedFromAccount:
            title = String(localized: "This Device Was Removed From the Account")
            message = String(
                localized:
                    "Another of your devices removed it, so it no longer syncs. Everything on it is still here. To use it with the account again, forget the account here and pair it anew."
            )
            remedies = [.forgetAccount]
        case .serverSaysRemoved:
            title = String(localized: "The Server Says This Device Was Removed")
            message = String(
                localized:
                    "Only the server claims this, and Daze couldn’t confirm it with your other devices. Nothing here was changed. Look at the devices on another one of yours. If this one is really out, forget the account here and pair it anew."
            )
            remedies = [.forgetAccount]
        case .notRecognized:
            title = String(localized: "The Server Doesn’t Know This Device")
            message = String(
                localized:
                    "Most likely the account was deleted on another device. Everything on this one is still here. Forget the account here to create or join another."
            )
            remedies = [.forgetAccount]
        case .pairAgain:
            title = String(localized: "This Device Has to Be Paired Again")
            message = String(
                localized:
                    "The account’s keys changed too often while this device was away. Nothing on it is lost. Forget the account here, then pair it anew."
            )
            remedies = [.forgetAccount]
        case .removalNeeded:
            title = String(localized: "A Device Left the Account")
            message = String(
                localized:
                    "It signed out, but it still has the account’s keys. Finish by removing it, which replaces them."
            )
            remedies = [.removeLeftDevice]
        case .removalUnfinished:
            title = String(localized: "A Removal Isn’t Finished")
            message =
                knowsRemoval
                ? String(
                    localized:
                        "Something changed after you agreed to it, so Daze stopped. The devices may be locked out already, but the account’s keys weren’t replaced. Look at it again, or drop it."
                )
                : String(
                    localized:
                        "Something changed after you agreed to it, so Daze stopped, and the account’s keys weren’t replaced. Remove the device again from the list below, or drop the removal."
                )
            remedies = knowsRemoval ? [.planRemovalAgain, .abandonRemoval] : [.abandonRemoval]
        case .devicesLeftOut(let names):
            title = String(localized: "Devices Lost Access")
            message = String(
                localized:
                    "When the device list was repaired, these were left out: \(Self.list(names)). Pair your own again. If you don’t know one, it is right that it’s out."
            )
            remedies = [.confirmDevices]
        case .newDevices(let names):
            title = String(localized: "New in Your Account")
            message = String(
                localized:
                    "These are new to this device: \(Self.list(names)). Remove any you don’t know from the list below."
            )
            remedies = [.confirmDevices]
        case .updateNeeded:
            title = String(localized: "Daze Needs an Update")
            message = String(
                localized:
                    "Another of your devices has a newer version, and some of what it synced can’t be read here until you update Daze on this one."
            )
            remedies = []
        case .tooManyCalendars:
            title = String(localized: "Too Many Calendars")
            message = String(
                localized:
                    "The account has no room for the alerts of more calendars, so some won’t reach your iPhone unless Daze is open there. Removing calendars you don’t need makes room."
            )
            remedies = [.showCalendars]
        }
    }

    private static func list(_ names: [String]) -> String {
        names.map(DeviceWording.name).formatted(.list(type: .and))
    }
}

nonisolated enum DeviceWording {
    /// What the device that this runs on is called in a sentence.
    #if os(macOS)
        static let thisDevice = String(localized: "this Mac")
        static let thisDeviceFirst = String(
            localized: "This Mac", comment: "At the beginning of a sentence")
    #else
        static let thisDevice = String(localized: "this iPhone")
        static let thisDeviceFirst = String(
            localized: "This iPhone", comment: "At the beginning of a sentence")
    #endif

    /// A device is without a name until it has told it.
    static func name(_ name: String) -> String {
        name.isEmpty ? String(localized: "Unnamed device") : name
    }

    /// Who let it in, as the end of a line that begins with when.
    static func origin(_ addedBy: AddedByView) -> String {
        switch addedBy {
        case .itself: String(localized: "It created the account")
        case .device(_, let name?): String(localized: "Added by \(Self.name(name))")
        case .device(_, nil): String(localized: "Added by a device that is gone")
        case .recoveryKey: String(localized: "Joined with the recovery key")
        }
    }
}
