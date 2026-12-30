import DazeFFI
import Foundation
import Security

/// The engine's `SecretStore`, kept in the Keychain as generic passwords under the app's
/// bundle ID. Items never sync through iCloud, can't be restored to another device, and are
/// readable after the first unlock, so alerts and syncing work while the screen is locked.
///
/// **One item is shared.** `sync-alert-keys` is in a Keychain group of its own, which the
/// iPhone's notification extension is in too and reads through `AlertKeySecrets`. The item opens
/// the text of alerts and nothing else. Every other item is in the app's own group, which the
/// entitlements list first because that is where the system puts an item that names no group.
///
/// **On the Mac** all of this takes the data protection keychain, which a build only gets with
/// the entitlements in `Config/Daze.entitlements` and a provisioning profile that allows them.
/// A build without them, such as one without a team, uses the login keychain instead:
/// - The login keychain ignores the accessibility class and the group. It is unlocked at login,
///   and moves to a new Mac along with the rest of the person's files.
/// - It ties each item to the signature of the build that made it, so macOS may ask for
///   permission when a build with another signature reads an item.
///
/// The two keychains don't see each other's items, so a build that changes from one to the
/// other starts without any.
nonisolated final class KeychainSecretStore: SecretStore {
    /// Which keychain this build can use.
    struct Access: Equatable, Sendable {
        var usesDataProtection: Bool
        /// The group for what the notification extension reads, with the team's prefix.
        var sharedGroup: String?

        static let ofThisBuild: Access = {
            let group = Bundle.main.object(forInfoDictionaryKey: "DazeKeychainGroup") as? String
            #if os(macOS)
                guard let group, entitledGroups.contains(group) else {
                    return Access(usesDataProtection: false)
                }
            #endif
            return Access(usesDataProtection: true, sharedGroup: group)
        }()

        #if os(macOS)
            private static var entitledGroups: [String] {
                guard let task = SecTaskCreateFromSelf(nil) else { return [] }
                let value = SecTaskCopyValueForEntitlement(
                    task, "keychain-access-groups" as CFString, nil)
                return value as? [String] ?? []
            }
        #endif
    }

    /// The app's items are under this name, also when its notification extension reads one.
    static let appService = "dev.abdeen.calendar"
    /// The items that go in the shared group.
    static let sharedKeys: Set<String> = ["sync-alert-keys"]

    private let service: String
    private let access: Access

    init(
        service: String = Bundle.main.bundleIdentifier ?? appService,
        access: Access = .ofThisBuild
    ) {
        self.service = service
        self.access = access
    }

    func get(key: String) throws -> Data? {
        var query = item(key)
        query[kSecReturnData] = true
        query[kSecMatchLimit] = kSecMatchLimitOne
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        if status == errSecItemNotFound { return nil }
        try check(status)
        guard let data = result as? Data else {
            // The item is there, so this must not look as if it were missing.
            throw SecretError.Failed(message: "an item has no data")
        }
        return data
    }

    func set(key: String, value: Data) throws {
        let new = newItem(key, value: value)
        let query = item(key)
        let changes = new.filter { query[$0.key] == nil }
        let status = SecItemUpdate(query as CFDictionary, changes as CFDictionary)
        guard status == errSecItemNotFound else { return try check(status) }
        try check(SecItemAdd(new as CFDictionary, nil))
    }

    func delete(key: String) throws {
        let status = SecItemDelete(item(key) as CFDictionary)
        guard status != errSecItemNotFound else { return }
        try check(status)
    }

    /// Finds the item.
    func item(_ key: String) -> [CFString: Any] {
        var item: [CFString: Any] = [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecAttrAccount: key,
            kSecAttrSynchronizable: false,
            kSecUseDataProtectionKeychain: access.usesDataProtection,
        ]
        if access.usesDataProtection, let group = access.sharedGroup, Self.sharedKeys.contains(key) {
            item[kSecAttrAccessGroup] = group
        }
        return item
    }

    /// Creates the item.
    func newItem(_ key: String, value: Data) -> [CFString: Any] {
        var item = item(key)
        item[kSecValueData] = value
        if access.usesDataProtection {
            item[kSecAttrAccessible] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        }
        return item
    }

    private func check(_ status: OSStatus) throws {
        if let error = Self.error(for: status) { throw error }
    }

    /// Nil for success. A keychain that is locked or that the person didn't unlock is
    /// `Unavailable`: the engine then waits, and doesn't take what it can't read for missing.
    static func error(for status: OSStatus) -> SecretError? {
        guard status != errSecSuccess else { return nil }
        let message = SecCopyErrorMessageString(status, nil) as String? ?? "OSStatus \(status)"
        return switch status {
        case errSecInteractionNotAllowed, errSecInteractionRequired, errSecNotAvailable,
            errSecAuthFailed, errSecUserCanceled:
            .Unavailable(message: message)
        default:
            .Failed(message: message)
        }
    }
}
