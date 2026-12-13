import Foundation

public struct EngineSessionConfiguration: Equatable, Sendable, CustomDebugStringConvertible {
    public let apiKey: String
    public let targetLang: String
    public let inputDevice: String?
    public let monitorSpeakers: Bool

    public init(apiKey: String, targetLang: String, inputDevice: String?, monitorSpeakers: Bool) {
        self.apiKey = apiKey
        self.targetLang = targetLang
        self.inputDevice = inputDevice
        self.monitorSpeakers = monitorSpeakers
    }

    public var debugDescription: String {
        ""
    }
}

public enum EngineSessionNotification: Equatable, Sendable {
    case message(EngineIncomingMessage)
    case terminated(exitCode: Int32)
}

public enum EngineTransportError: Error, Equatable, Sendable {
    case executableNotFound(String)
    case launchFailed(String)
    case writeFailed(String)
    case deviceQueryFailed(String)
    case unexpectedEOF
}

public protocol EngineSessionHandling: AnyObject, Sendable {
    var sessionID: UUID { get }
    func send(_ command: EngineCommand) throws
    func terminate()
}

public protocol EngineClientControlling: Sendable {
    func queryDevices() async throws -> FfiDeviceSnapshot
    func startSession(
        configuration: EngineSessionConfiguration,
        onNotification: @escaping @Sendable (UUID, EngineSessionNotification) -> Void
    ) throws -> any EngineSessionHandling
}

public final class ProcessEngineClient: EngineClientControlling, @unchecked Sendable {
    public let executableURLProvider: @Sendable () -> URL?
    public let arguments: [String]

    public init(
        executableURLProvider: @escaping @Sendable () -> URL? = ProcessEngineClient.defaultExecutableURL,
        arguments: [String] = []
    ) {
        self.executableURLProvider = executableURLProvider
        self.arguments = arguments
    }

    public static func defaultExecutableURL() -> URL? {
        nil
    }

    public func queryDevices() async throws -> FfiDeviceSnapshot {
        throw EngineTransportError.executableNotFound("sonlo-engine")
    }

    public func startSession(
        configuration: EngineSessionConfiguration,
        onNotification: @escaping @Sendable (UUID, EngineSessionNotification) -> Void
    ) throws -> any EngineSessionHandling {
        throw EngineTransportError.executableNotFound("sonlo-engine")
    }
}
