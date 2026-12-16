import Foundation
import Security

public protocol ProfileKeyStoring: Sendable {
    func loadOrCreateProfileKey() throws -> String
    func loadProfileKey() throws -> String?
    func deleteProfileKey() throws
    func hasProfileKey() -> Bool
}

protocol ProfileKeyItems: Sendable {
    func read(_ query: [String: Any]) throws -> Data?
    func add(_ query: [String: Any]) throws
    func delete(_ query: [String: Any]) throws
}

private struct KeychainProfileItems: ProfileKeyItems {
    func read(_ query: [String: Any]) throws -> Data? {
        var result: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess else { throw KeychainError.unexpectedStatus(status) }
        guard let data = result as? Data else { throw KeychainError.encodingFailed }
        return data
    }

    func add(_ query: [String: Any]) throws {
        let status = SecItemAdd(query as CFDictionary, nil)
        guard status == errSecSuccess else { throw KeychainError.unexpectedStatus(status) }
    }

    func delete(_ query: [String: Any]) throws {
        let status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else {
            throw KeychainError.unexpectedStatus(status)
        }
    }
}

public final class SystemProfileKeyStore: ProfileKeyStoring, CustomDebugStringConvertible {
    private let items: any ProfileKeyItems

    public convenience init() {
        self.init(items: KeychainProfileItems())
    }

    init(items: any ProfileKeyItems) {
        self.items = items
    }

    public var debugDescription: String { "SystemProfileKeyStore(<redacted>)" }

    private var query: [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "dev.sonlo.macos",
            kSecAttrAccount as String: "personal_voice_master_key",
        ]
    }

    public func loadOrCreateProfileKey() throws -> String {
        if let existing = try loadProfileKey() { return existing }
        var bytes = [UInt8](repeating: 0, count: 32)
        let status = SecRandomCopyBytes(kSecRandomDefault, 32, &bytes)
        guard status == errSecSuccess else { throw KeychainError.unexpectedStatus(status) }
        let data = Data(bytes)
        var attributes = query
        attributes[kSecValueData as String] = data
        attributes[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        do {
            try items.add(attributes)
        } catch KeychainError.unexpectedStatus(errSecDuplicateItem) {
            // Another process created the master key between the lookup and the add.
            guard let existing = try loadProfileKey() else {
                throw KeychainError.unexpectedStatus(errSecItemNotFound)
            }
            return existing
        }
        return data.base64EncodedString()
    }

    public func loadProfileKey() throws -> String? {
        var lookup = query
        lookup[kSecReturnData as String] = true
        lookup[kSecMatchLimit as String] = kSecMatchLimitOne
        guard let data = try items.read(lookup) else { return nil }
        guard data.count == 32 else { throw KeychainError.encodingFailed }
        return data.base64EncodedString()
    }

    public func deleteProfileKey() throws {
        try items.delete(query)
    }

    public func hasProfileKey() -> Bool {
        (try? loadProfileKey()) != nil
    }
}
