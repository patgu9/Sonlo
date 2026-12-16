import Foundation
import Security
import Testing
import os
@testable import SonloMacCore

private final class InMemoryProfileKeyStore: ProfileKeyItems {
    let item = OSAllocatedUnfairLock<Data?>(initialState: nil)

    func read(_ query: [String: Any]) throws -> Data? {
        checkIdentity(query)
        return item.withLock { $0 }
    }

    func add(_ query: [String: Any]) throws {
        checkIdentity(query)
        #expect(query[kSecAttrAccessible as String] as? String == kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly as String)
        let data = try #require(query[kSecValueData as String] as? Data)
        try item.withLock {
            guard $0 == nil else { throw KeychainError.unexpectedStatus(errSecDuplicateItem) }
            $0 = data
        }
    }

    func delete(_ query: [String: Any]) throws {
        checkIdentity(query)
        item.withLock { $0 = nil }
    }

    private func checkIdentity(_ query: [String: Any]) {
        #expect(query[kSecClass as String] as? String == kSecClassGenericPassword as String)
        #expect(query[kSecAttrService as String] as? String == "dev.sonlo.macos")
        #expect(query[kSecAttrAccount as String] as? String == "personal_voice_master_key")
    }
}

struct ProfileKeyStoreTests {
    @Test func keyPersistsAcrossStoresAndDeletes() throws {
        let items = InMemoryProfileKeyStore()
        let store: any ProfileKeyStoring = SystemProfileKeyStore(items: items)
        #expect(!store.hasProfileKey())
        #expect(try store.loadProfileKey() == nil)
        let key = try store.loadOrCreateProfileKey()
        #expect(Data(base64Encoded: key)?.count == 32)
        let reopened = SystemProfileKeyStore(items: items)
        #expect(reopened.hasProfileKey())
        #expect(try reopened.loadProfileKey() == key)
        #expect(try reopened.loadOrCreateProfileKey() == key)
        #expect(String(reflecting: reopened) == "SystemProfileKeyStore(<redacted>)")
        #expect(!String(reflecting: reopened).contains(key))
        try reopened.deleteProfileKey()
        try reopened.deleteProfileKey()
        #expect(!store.hasProfileKey())
        #expect(try store.loadProfileKey() == nil)
        #expect(try store.loadOrCreateProfileKey() != key)
    }

    @Test func malformedStoredKeyIsNeverReplaced() {
        let items = InMemoryProfileKeyStore()
        items.item.withLock { $0 = Data([1]) }
        let store = SystemProfileKeyStore(items: items)
        #expect(throws: KeychainError.encodingFailed) { try store.loadOrCreateProfileKey() }
        #expect(items.item.withLock { $0 } == Data([1]))
    }
}
