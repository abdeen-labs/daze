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
/// **macOS:** Release builds always use the data protection keychain, which the entitlements in
/// `Config/Daze.entitlements` open to them. macOS lets no other app read those items unless it is
/// signed by the same team for the same access group. Debug builds have no provisioning profile, so
/// they use the login keychain, which ignores accessibility and access groups and asks the user
/// before another app reads an item. The two keychains share no items.
nonisolated final class KeychainSecretStore: SecretStore {
    enum Keychain: Equatable, Sendable {
        /// `sharedGroup` is the access group, with its team prefix, that the notification service
        /// extension can read.
        case dataProtection(sharedGroup: String)
        #if DEBUG && os(macOS)
            case login
        #endif

        static var ofThisBuild: Keychain {
            #if DEBUG && os(macOS)
                .login
            #else
                .dataProtection(sharedGroup: buildValue("DazeKeychainGroup"))
            #endif
        }
    }

    /// Keychain service identifier shared by the app and its notification service extension
    /// (configured per build in `Config/BundleID.xcconfig`).
    static let appService = buildValue("DazeAppID")
    /// Keys stored in the shared Keychain access group.
    static let sharedKeys: Set<String> = ["sync-alert-keys"]

    private let service: String
    private let keychain: Keychain

    init(service: String = appService, keychain: Keychain = .ofThisBuild) {
        self.service = service
        self.keychain = keychain
    }

    /// Reads a value the build puts in Info.plist. Stops without it, because guessing could reach
    /// the items of another build.
    private static func buildValue(_ key: String) -> String {
        guard let value = Bundle.main.object(forInfoDictionaryKey: key) as? String, !value.isEmpty
        else { fatalError("\(key) is missing from Info.plist") }
        return value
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
        ]
        switch keychain {
        case .dataProtection(let sharedGroup):
            item[kSecUseDataProtectionKeychain] = true
            if Self.sharedKeys.contains(key) { item[kSecAttrAccessGroup] = sharedGroup }
        #if DEBUG && os(macOS)
            case .login:
                item[kSecUseDataProtectionKeychain] = false
        #endif
        }
        return item
    }

    /// Attribute dictionary for adding a new item.
    func newItem(_ key: String, value: Data) -> [CFString: Any] {
        var item = item(key)
        item[kSecValueData] = value
        if case .dataProtection = keychain {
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
