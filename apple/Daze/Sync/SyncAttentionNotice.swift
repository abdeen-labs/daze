import DazeFFI
import Foundation

/// User action that resolves a sync attention item.
nonisolated enum SyncRemedy: Hashable, Sendable {
    case signOut
    case replaceRecoveryKey
    /// Acknowledges only the exact device IDs named in the notice.
    case acknowledge(deviceIDs: [String])
    case showCalendars

    var label: LocalizedStringResource {
        switch self {
        case .signOut: "Sign out…"
        case .replaceRecoveryKey: "Replace recovery key…"
        case .acknowledge: "OK"
        case .showCalendars: "Show calendars"
        }
    }
}

/// User-facing title, message, and action for a `SyncAttention` state.
nonisolated struct SyncAttentionNotice: Equatable, Sendable {
    let title: String
    let message: String
    let remedy: SyncRemedy?

    /// Pass `newDevices` from the loaded device list so the notice names the exact devices that
    /// its acknowledge action will mark as seen.
    init(_ attention: SyncAttention, newDevices: [DeviceView] = []) {
        switch attention {
        case .signedOut:
            title = String(
                localized: "\(DeviceWording.thisDeviceFirst) can’t sync with your account")
            message = String(
                localized:
                    "It may have been removed, or the account may have been deleted. Sign out, then pair again. Local calendars, rules, and settings remain on \(DeviceWording.thisDevice)."
            )
            remedy = .signOut
        case .recoveryKeyUsed:
            title = String(localized: "Recovery key compromised")
            message = String(
                localized:
                    "An unapproved device used your recovery key. Replace it to revoke access.")
            remedy = .replaceRecoveryKey
        case .newDevices(let reported):
            let names = newDevices.isEmpty ? reported : newDevices.map(\.name)
            let list = names.map(DeviceWording.name).formatted(.list(type: .and))
            if names.count == 1 {
                title = String(localized: "New device")
                message = String(
                    localized:
                        "\(list) was added to your account. Remove it below if you don’t recognize it.")
            } else {
                title = String(localized: "New devices")
                message = String(
                    localized:
                        "\(list) were added to your account. Remove any you don’t recognize below.")
            }
            remedy = newDevices.isEmpty ? nil : .acknowledge(deviceIDs: newDevices.map(\.id))
        case .updateNeeded:
            title = String(localized: "Update required")
            message = String(
                localized:
                    "Another device is running a newer version of Daze. Update Daze on this device to read all synced changes."
            )
            remedy = nil
        case .tooManyCalendars:
            title = String(localized: "Too many calendars")
            message = String(
                localized:
                    "Alert sync has reached the calendar limit, so some alerts won’t reach your iPhone in the background. Remove unused calendars to free space."
            )
            remedy = .showCalendars
        }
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

    static func removalQuestion(_ kind: DeviceKind?) -> String {
        switch kind {
        case .mac: String(localized: "Remove this Mac?")
        case .iphone: String(localized: "Remove this iPhone?")
        case nil: String(localized: "Remove this device?")
        }
    }
}

/// Confirmation flow for signing out of or deleting a sync account.
nonisolated enum Leaving: Equatable, Sendable {
    case signOut, delete

    var question: LocalizedStringResource {
        switch self {
        case .signOut: "Sign out on \(DeviceWording.thisDevice)?"
        case .delete: "Delete your account?"
        }
    }

    var confirm: LocalizedStringResource {
        switch self {
        case .signOut: "Sign out"
        case .delete: "Delete account"
        }
    }

    var activity: EngineActivity {
        switch self {
        case .signOut: .signOut
        case .delete: .deleteAccount
        }
    }

    /// Confirmation message. `isOut` is true when this device can no longer sync; `isOnlyDevice`
    /// is nil when the device list has not loaded.
    func message(isOut: Bool, isOnlyDevice: Bool?) -> String {
        switch self {
        case .delete:
            return String(
                localized:
                    "Stops syncing on all devices and disables iPhone alerts while Daze is closed. Local calendars, rules, and settings remain on each device. This can’t be undone, even with your recovery key."
            )
        case .signOut:
            let stays = String(
                localized:
                    "Local calendars, rules, and settings remain on \(DeviceWording.thisDevice).")
            if isOut { return stays }
            #if os(macOS)
                let stops = String(localized: "This Mac stops syncing.")
            #else
                let stops = String(
                    localized:
                        "This iPhone stops syncing and won’t receive alerts while Daze is closed.")
            #endif
            let gettingBack: String? =
                switch isOnlyDevice {
                case true?:
                    String(
                        localized:
                            "This is your only device. You’ll need your recovery key to sign back in."
                    )
                case false?: nil
                case nil:
                    String(
                        localized:
                            "If this is your only device, you’ll need your recovery key to sign back in."
                    )
                }
            return [stops, stays, gettingBack].compactMap(\.self).joined(separator: " ")
        }
    }
}
