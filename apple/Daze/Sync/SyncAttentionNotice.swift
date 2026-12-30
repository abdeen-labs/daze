import DazeFFI
import Foundation

/// User action that resolves a sync attention item.
nonisolated enum SyncRemedy: Hashable, Sendable {
    /// Rotates keys and repairs the device list without removing a device.
    case repairList
    /// Rotates account keys.
    case replaceKeys
    /// Removes signed-out devices.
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
        case .abandonRemoval: "Cancel Removal"
        case .forgetAccount: "Forget Account…"
        case .confirmDevices: "Confirm Devices"
        case .showCalendars: "Show Calendars"
        }
    }
}

/// User-facing title, message, and actions for a `SyncAttention` state.
nonisolated struct SyncAttentionNotice: Equatable, Sendable {
    let title: String
    let message: String
    /// Primary action first; empty when no in-app action applies.
    let remedies: [SyncRemedy]

    /// `duringAlarm` indicates the device list itself is untrusted; `knowsRemoval` indicates the
    /// target devices of a stalled removal are known.
    init(_ attention: SyncAttention, duringAlarm: Bool = false, knowsRemoval: Bool = false) {
        switch attention {
        case .deviceListAlarm:
            title = String(localized: "Untrusted Device List")
            message = String(
                localized:
                    "The server’s device list doesn’t match what this device trusts. Repairing it replaces account keys and requires a new recovery key; recently added devices may need to be paired again."
            )
            // If the server list has already recovered, confirming devices clears the alarm.
            remedies = [.repairList, .confirmDevices]
        case .unlistedDevices:
            title = String(localized: "Unapproved Device on Server")
            message =
                duringAlarm
                ? String(
                    localized:
                        "This may be your own recently added device. Check it first, or remove any unrecognized device below."
                )
                : String(
                    localized:
                        "None of your devices approved it. A device joining with your recovery key appears here briefly; if it remains, remove it below."
                )
            remedies = []
        case .recoveryKeyExposed:
            title = String(localized: "Recovery Key Compromised")
            message = String(
                localized:
                    "An unapproved device used your recovery key. Replace your account keys and create a new recovery key."
            )
            remedies = [.replaceKeys]
        case .removedFromAccount:
            title = String(localized: "Device Removed From Account")
            message = String(
                localized:
                    "Another one of your devices removed it, so syncing has stopped while local data remains. Forget the account here and pair it again to resume syncing."
            )
            remedies = [.forgetAccount]
        case .serverSaysRemoved:
            title = String(localized: "Server Says This Device Was Removed")
            message = String(
                localized:
                    "Only the server claims this; your other devices haven’t confirmed it. Check another device, then forget the account here and pair it again if this device was removed."
            )
            remedies = [.forgetAccount]
        case .notRecognized:
            title = String(localized: "Device Not Recognized")
            message = String(
                localized:
                    "The account may have been deleted on another device. Local data remains; forget the account here to create or join another."
            )
            remedies = [.forgetAccount]
        case .pairAgain:
            title = String(localized: "Pair This Device Again")
            message = String(
                localized:
                    "Account keys changed too many times while this device was offline. Forget the account here and pair it again to resume syncing."
            )
            remedies = [.forgetAccount]
        case .removalNeeded:
            title = String(localized: "Device Signed Out")
            message = String(
                localized:
                    "A signed-out device still holds account keys. Remove it to replace your keys."
            )
            remedies = [.removeLeftDevice]
        case .removalUnfinished:
            title = String(localized: "Incomplete Device Removal")
            message =
                knowsRemoval
                ? String(
                    localized:
                        "Account state changed mid-removal, so account keys weren’t replaced. Review the removal again or cancel it."
                )
                : String(
                    localized:
                        "Account state changed mid-removal, so account keys weren’t replaced. Remove the device again below or cancel the removal."
                )
            remedies = knowsRemoval ? [.planRemovalAgain, .abandonRemoval] : [.abandonRemoval]
        case .devicesLeftOut(let names):
            title = String(localized: "Devices Lost Access")
            message = String(
                localized:
                    "Repairing the device list removed: \(Self.list(names)). Pair your own devices again. If you don’t recognize a device, leave it removed."
            )
            remedies = [.confirmDevices]
        case .newDevices(let names):
            title = String(localized: "New Devices")
            message = String(
                localized:
                    "Added since your last check: \(Self.list(names)). Remove any you don’t recognize below."
            )
            remedies = [.confirmDevices]
        case .updateNeeded:
            title = String(localized: "Update Required")
            message = String(
                localized:
                    "Another device is running a newer version of Daze. Update Daze on this device to read all synced changes."
            )
            remedies = []
        case .tooManyCalendars:
            title = String(localized: "Too Many Calendars")
            message = String(
                localized:
                    "Alert sync has reached the calendar limit, so some alerts won’t reach your iPhone in the background. Remove unused calendars to free space."
            )
            remedies = [.showCalendars]
        }
    }

    private static func list(_ names: [String]) -> String {
        names.map(DeviceWording.name).formatted(.list(type: .and))
    }
}

nonisolated enum DeviceWording {
    /// Phrase for this device within a sentence.
    #if os(macOS)
        static let thisDevice = String(localized: "this Mac")
        static let thisDeviceFirst = String(
            localized: "This Mac", comment: "At the beginning of a sentence")
    #else
        static let thisDevice = String(localized: "this iPhone")
        static let thisDeviceFirst = String(
            localized: "This iPhone", comment: "At the beginning of a sentence")
    #endif

    /// Fallback name before a device reports its own.
    static func name(_ name: String) -> String {
        name.isEmpty ? String(localized: "Unnamed device") : name
    }

    /// Describes how a device joined the account.
    static func origin(_ addedBy: AddedByView) -> String {
        switch addedBy {
        case .itself: String(localized: "Created account")
        case .device(_, let name?): String(localized: "Added by \(Self.name(name))")
        case .device(_, nil): String(localized: "Added by a removed device")
        case .recoveryKey: String(localized: "Joined with recovery key")
        }
    }
}
