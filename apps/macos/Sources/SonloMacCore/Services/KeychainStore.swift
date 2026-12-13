import Foundation

public enum KeychainError: Error, Equatable, Sendable {
    case unexpectedStatus(OSStatus)
    case encodingFailed
}

public protocol KeychainStoring: Sendable {
    func saveAPIKey(_ apiKey: String) throws
    func loadAPIKey() throws -> String?
    func deleteAPIKey() throws
    func hasAPIKey() -> Bool
}

public final class SystemKeychainStore: KeychainStoring, @unchecked Sendable {
    public let service: String
    public let account: String

    public init(service: String = "dev.sonlo.macos", account: String = "gemini_api_key") {
        self.service = service
        self.account = account
    }

    public func saveAPIKey(_ apiKey: String) throws {}
    public func loadAPIKey() throws -> String? { nil }
    public func deleteAPIKey() throws {}
    public func hasAPIKey() -> Bool { false }
}

public final class InMemoryKeychainStore: KeychainStoring, @unchecked Sendable {
    private let lock = NSLock()
    private var storedKey: String?

    public init(initialKey: String? = nil) {
        self.storedKey = initialKey
    }

    public func saveAPIKey(_ apiKey: String) throws {
        lock.withLock { storedKey = apiKey }
    }

    public func loadAPIKey() throws -> String? {
        lock.withLock { storedKey }
    }

    public func deleteAPIKey() throws {
        lock.withLock { storedKey = nil }
    }

    public func hasAPIKey() -> Bool {
        lock.withLock { !(storedKey ?? "").isEmpty }
    }
}
