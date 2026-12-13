import Foundation

public enum FfiPlatform: String, Codable, Equatable, Sendable {
    case macOs = "mac_os"
    case windows = "windows"
    case other = "other"
}

public enum OutputRouteKind: String, Codable, Equatable, Sendable {
    case builtInSpeaker = "built_in_speaker"
    case externalSpeaker = "external_speaker"
    case headphones = "headphones"
    case virtual = "virtual"
    case unknown = "unknown"

    public var chineseLabel: String {
        ""
    }
}

public enum PlatformAecCapability: String, Codable, Equatable, Sendable {
    case macOsVoiceProcessingIo = "mac_os_voice_processing_io"
    case windowsWasapiAec = "windows_wasapi_aec"
    case none = "none"

    public var chineseLabel: String {
        ""
    }
}

public enum TransportState: String, Codable, Equatable, Hashable, Sendable {
    case disconnected = "Disconnected"
    case connecting = "Connecting"
    case ready = "Ready"
    case translating = "Translating"
    case tail = "Tail"
    case passthroughIdle = "PassthroughIdle"
    case passthroughLive = "PassthroughLive"

    public var canonicalLabel: String {
        ""
    }

    public var isSessionActive: Bool {
        false
    }

    public var isLiveSpeaking: Bool {
        false
    }
}

public struct FfiAudioDevice: Codable, Equatable, Identifiable, Sendable {
    public let uid: String
    public let name: String
    public let isDefault: Bool

    public var id: String { uid }

    public init(uid: String, name: String, isDefault: Bool) {
        self.uid = uid
        self.name = name
        self.isDefault = isDefault
    }

    enum CodingKeys: String, CodingKey {
        case uid
        case name
        case isDefault = "is_default"
    }
}

public struct FfiDeviceSnapshot: Codable, Equatable, Sendable {
    public let platform: FfiPlatform
    public let physicalMics: [FfiAudioDevice]
    public let virtualMicReady: Bool
    public let defaultMicLoopback: Bool
    public let outputRoute: OutputRouteKind
    public let aecCapability: PlatformAecCapability

    public init(
        platform: FfiPlatform,
        physicalMics: [FfiAudioDevice],
        virtualMicReady: Bool,
        defaultMicLoopback: Bool,
        outputRoute: OutputRouteKind,
        aecCapability: PlatformAecCapability
    ) {
        self.platform = platform
        self.physicalMics = physicalMics
        self.virtualMicReady = virtualMicReady
        self.defaultMicLoopback = defaultMicLoopback
        self.outputRoute = outputRoute
        self.aecCapability = aecCapability
    }

    enum CodingKeys: String, CodingKey {
        case platform
        case physicalMics = "physical_mics"
        case virtualMicReady = "virtual_mic_ready"
        case defaultMicLoopback = "default_mic_loopback"
        case outputRoute = "output_route"
        case aecCapability = "aec_capability"
    }
}

public enum FfiAppEvent: Equatable, Sendable {
    case sessionReady(targetLang: String, route: String, aecStatus: String)
    case stateChanged(state: TransportState, stateLabel: String, targetLang: String)
    case languageChanged(targetLang: String, ready: Bool)
    case transcriptUpdate(turnGen: UInt64, isInput: Bool, text: String, languageCode: String?, finished: Bool)
    case turnCompleted(turnGen: UInt64, turnsCompleted: Int)
    case screenLockReleased(state: TransportState)
    case connectionStatus(degraded: Bool, message: String)
    case error(message: String)
    case sessionStopped(turnsCompleted: Int)
}

public enum EngineIncomingMessage: Equatable, Sendable {
    case devices(FfiDeviceSnapshot)
    case event(FfiAppEvent)
    case failure(code: String)
}

public enum EngineCommand: Equatable, Sendable, CustomDebugStringConvertible {
    case devices
    case start(apiKey: String, targetLang: String, inputDevice: String?, monitorSpeakers: Bool)
    case down
    case up
    case lock
    case stop

    public var debugDescription: String {
        ""
    }
}

public enum EngineProtocolError: Error, Equatable, Sendable {
    case invalidUTF8
    case malformedLine(String)
    case unknownMessage
}

public enum EngineProtocolCodec {
    public static func encodeLine(_ command: EngineCommand) throws -> Data {
        Data()
    }

    public static func decodeLine(_ line: Data) throws -> EngineIncomingMessage {
        throw EngineProtocolError.unknownMessage
    }
}

public struct JSONLineBuffer: Sendable {
    public init() {}

    public mutating func append(_ chunk: Data) -> [Data] {
        []
    }

    public mutating func finish() -> Data? {
        nil
    }
}
