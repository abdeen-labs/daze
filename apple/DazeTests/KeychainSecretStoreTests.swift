import DazeFFI
import Foundation
import Security
import Testing

@testable import Daze

struct KeychainSecretStoreTests {
    @Test func storesReadsReplacesAndDeletes() throws {
        let store = KeychainSecretStore(service: "dev.abdeen.calendar.tests")
        let key = "test-\(UUID().uuidString)"
        defer { try? store.delete(key: key) }

        #expect(try store.get(key: key) == nil)
        try store.set(key: key, value: Data("first".utf8))
        #expect(try store.get(key: key) == Data("first".utf8))
        try store.set(key: key, value: Data([0, 255, 1]))
        #expect(try store.get(key: key) == Data([0, 255, 1]))
        try store.delete(key: key)
        #expect(try store.get(key: key) == nil)
        // Deleting what isn't there succeeds.
        try store.delete(key: key)
    }
}

#if os(iOS)
    /// The simulator's keychain keeps the class and the group of an item, as an iPhone's does.
    struct KeychainAttributeTests {
        @Test(arguments: ["sync-alert-keys", "sync-account"])
        func anItemEndsUpInItsGroupAndStaysOnTheDevice(key: String) throws {
            let store = KeychainSecretStore(service: "dev.abdeen.calendar.tests.attributes")
            defer { try? store.delete(key: key) }
            try store.set(key: key, value: Data("secret".utf8))
            var query = store.item(key)
            query[kSecReturnAttributes] = true
            var result: CFTypeRef?
            #expect(SecItemCopyMatching(query as CFDictionary, &result) == errSecSuccess)
            let found = try #require(result as? [String: Any])
            #expect(
                found[kSecAttrAccessible as String] as? String
                    == kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly as String)
            let group = try #require(found[kSecAttrAccessGroup as String] as? String)
            #expect(group.hasSuffix(".shared") == (key == "sync-alert-keys"), "\(group)")
        }
    }
#endif

/// Verifies Keychain query dictionaries built by the store without touching the actual Keychain.
struct KeychainItemTests {
    private let store = KeychainSecretStore(
        service: "dev.abdeen.calendar.tests",
        keychain: .dataProtection(sharedGroup: "TEAM.shared"))

    @Test(arguments: ["sync-account", "sync-alert-keys", "sync-setup", "sync-removal"])
    func syncSecretsStayOnThisDeviceAndOpenAfterTheFirstUnlock(key: String) {
        let item = store.newItem(key, value: Data("secret".utf8))
        #expect(
            item[kSecAttrAccessible] as! CFString
                == kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly)
        #expect(item[kSecAttrSynchronizable] as? Bool == false)
        #expect(item[kSecUseDataProtectionKeychain] as? Bool == true)
    }

    @Test func onlyTheAlertKeysAreShared() {
        #expect(store.item("sync-alert-keys")[kSecAttrAccessGroup] as? String == "TEAM.shared")
        for key in ["sync-account", "sync-setup", "sync-removal", "google-account"] {
            #expect(store.item(key)[kSecAttrAccessGroup] == nil, "\(key)")
        }
    }

    #if os(macOS)
        /// macOS debug builds lack the Keychain sharing entitlement, so specifying an access group
        /// causes every call to fail.
        @Test func aDebugBuildOnTheMacKeepsToTheLoginKeychain() {
            let item = KeychainSecretStore().newItem("sync-alert-keys", value: Data())
            #expect(item[kSecUseDataProtectionKeychain] as? Bool == false)
            #expect(item[kSecAttrAccessGroup] == nil)
        }
    #endif

    @Test(arguments: [errSecInteractionNotAllowed, errSecNotAvailable, errSecUserCanceled])
    func aLockedKeychainIsUnavailable(status: OSStatus) {
        guard case .Unavailable? = KeychainSecretStore.error(for: status) else {
            Issue.record("\(status) isn't reported as unavailable")
            return
        }
    }

    @Test func anotherFailureIsNotTakenForALockedKeychain() {
        guard case .Failed? = KeychainSecretStore.error(for: errSecMissingEntitlement) else {
            Issue.record("A missing entitlement would look like a locked Keychain")
            return
        }
        #expect(KeychainSecretStore.error(for: errSecSuccess) == nil)
    }
}
