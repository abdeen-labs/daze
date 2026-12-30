import DazeFFI
import Foundation
import Security

/// Keychain-backed `SecretStore` using generic passwords under the app's bundle ID.
/// Items do not sync through iCloud, cannot be restored to another device, and are accessible
/// after first unlock so alerts and syncing work while the screen is locked.
///
/// **Shared item:** `sync-alert-keys` lives in a dedicated Keychain access group shared with the
/// iOS notification service extension (`AlertKeySecrets`), exposing only alert decryption keys.
/// All other items stay in the app's primary access group.
///
/// **macOS:** Uses the data protection keychain when signed with the entitlements in
/// `Config/Daze.entitlements` and a matching provisioning profile. Unsigned/ad-hoc builds fall back
/// to the login keychain:
/// - The login keychain ignores accessibility class and access groups, unlocks at login, and
///   migrates with the user's files.
/// - Items are bound to the creating build's code signature, so macOS may prompt when another
///   signature reads them.
///
/// The data protection and login keychains do not share items.
nonisolated final class KeychainSecretStore: SecretStore {
    /// Keychain configuration available to this build.
    struct Access: Equatable, Sendable {
        var usesDataProtection: Bool
        /// Shared access group (with team prefix) readable by the notification service extension.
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

    /// The app's bundle ID, also in its notification service extension, which has another of its
    /// own. Debug builds have a different one (`Config/BundleID.xcconfig`).
    static let appService =
        Bundle.main.object(forInfoDictionaryKey: "DazeAppID") as? String ?? "dev.abdeen.calendar"
    /// Keys stored in the shared Keychain access group.
    static let sharedKeys: Set<String> = ["sync-alert-keys"]

    private let service: String
    private let access: Access

    init(
        service: String = appService,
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
            // Item exists, so throw an error rather than returning nil.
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

    /// Base query dictionary for locating an item.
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

    /// Attribute dictionary for adding a new item.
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

    /// Returns nil on success. Maps locked/unavailable keychain states to `.Unavailable` so the
    /// engine retries later instead of treating secrets as missing.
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
