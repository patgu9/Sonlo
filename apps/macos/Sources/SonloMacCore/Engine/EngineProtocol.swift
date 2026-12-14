import Foundation

public enum FfiPlatform: String, Codable, Equatable, Sendable {
    case macOs = "mac_os"
    case windows = "windows"
    case other = "other"

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try container.decode(String.self)
        self = FfiPlatform(rawValue: raw) ?? .other
    }
}

public enum OutputRouteKind: String, Codable, Equatable, Sendable {
    case builtInSpeaker = "built_in_speaker"
    case externalSpeaker = "external_speaker"
    case headphones = "headphones"
    case virtual = "virtual"
    case unknown = "unknown"

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try container.decode(String.self)
        self = OutputRouteKind(rawValue: raw) ?? .unknown
    }

    public var chineseLabel: String {
        switch self {
        case .builtInSpeaker:
            return "内置扬声器"
        case .externalSpeaker:
            return "外接扬声器"
        case .headphones:
            return "耳机"
        case .virtual:
            return "虚拟输出设备"
        case .unknown:
            return "未知输出"
        }
    }
}

public enum PlatformAecCapability: String, Codable, Equatable, Sendable {
    case macOsVoiceProcessingIo = "mac_os_voice_processing_io"
    case windowsWasapiAec = "windows_wasapi_aec"
    case none = "none"

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try container.decode(String.self)
        self = PlatformAecCapability(rawValue: raw) ?? .none
    }

    public var chineseLabel: String {
        switch self {
        case .macOsVoiceProcessingIo:
            return "macOS 语音处理回声消除 (VoiceProcessingIO)"
        case .windowsWasapiAec:
            return "Windows WASAPI 回声消除"
        case .none:
            return "未启用硬件回声消除"
        }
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
        switch self {
        case .disconnected:
            return "未连接"
        case .connecting:
            return "连接中"
        case .ready:
            return "已就绪（静音）"
        case .translating:
            return "拾音与翻译中"
        case .tail:
            return "尾音播报中"
        case .passthroughIdle:
            return "原声直通（待机静音）"
        case .passthroughLive:
            return "原声直通（原声输出中）"
        }
    }

    public var isSessionActive: Bool {
        self != .disconnected
    }

    public var isLiveSpeaking: Bool {
        switch self {
        case .translating, .tail, .passthroughLive:
            return true
        case .disconnected, .connecting, .ready, .passthroughIdle:
            return false
        }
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
    case start(apiKey: String, targetLang: String, inputDevice: String?, monitorSpeakers: Bool, pipeline: TranslationModel? = nil, voice: GeminiVoice? = nil)
    case down
    case up
    case lock
    case stop

    public var debugDescription: String {
        switch self {
        case .devices:
            return "EngineCommand.devices"
        case let .start(_, targetLang, inputDevice, monitorSpeakers, _, _):
            let mic = inputDevice ?? "null"
            return "EngineCommand.start(apiKey: <redacted>, targetLang: \(targetLang), inputDevice: \(mic), monitorSpeakers: \(monitorSpeakers))"
        case .down:
            return "EngineCommand.down"
        case .up:
            return "EngineCommand.up"
        case .lock:
            return "EngineCommand.lock"
        case .stop:
            return "EngineCommand.stop"
        }
    }
}

public enum EngineProtocolError: Error, Equatable, Sendable {
    case invalidUTF8
    case malformedLine(String)
    case unknownMessage
}

private struct SimpleCommandPayload: Encodable {
    let cmd: String
}

struct StartCommandPayload: Encodable, CustomDebugStringConvertible {
    let cmd: String = "start"
    let apiKey: String
    let targetLang: String
    let inputDevice: String?
    let monitorSpeakers: Bool
    var voice: GeminiVoice? = nil
    let pipeline: TranslationModel?

    var debugDescription: String {
        let mic = inputDevice ?? "null"
        let model = pipeline?.rawValue ?? "null"
        return "StartCommandPayload(cmd: \(cmd), apiKey: <redacted>, targetLang: \(targetLang), inputDevice: \(mic), monitorSpeakers: \(monitorSpeakers), pipeline: \(model))"
    }

    enum CodingKeys: String, CodingKey {
        case cmd
        case apiKey = "api_key"
        case targetLang = "target_lang"
        case inputDevice = "input_device"
        case pipeline
        case voice = "voice_name"
        case monitorSpeakers = "monitor_speakers"
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(cmd, forKey: .cmd)
        try container.encode(apiKey, forKey: .apiKey)
        try container.encode(targetLang, forKey: .targetLang)
        // Always emit explicit null when inputDevice is nil per helper protocol.
        try container.encode(inputDevice, forKey: .inputDevice)
        try container.encodeIfPresent(voice?.name, forKey: .voice)
        try container.encodeIfPresent(pipeline?.rawValue, forKey: .pipeline)
        try container.encode(monitorSpeakers, forKey: .monitorSpeakers)
    }
}

private struct DevicesEnvelope: Decodable {
    let devices: FfiDeviceSnapshot
}

private struct FailureEnvelope: Decodable {
    let failure: String
}

private struct SessionReadyPayload: Decodable {
    let targetLang: String
    let route: String
    let aecStatus: String

    enum CodingKeys: String, CodingKey {
        case targetLang = "target_lang"
        case route
        case aecStatus = "aec_status"
    }
}

private struct StateChangedPayload: Decodable {
    let state: TransportState
    let stateLabel: String
    let targetLang: String

    enum CodingKeys: String, CodingKey {
        case state
        case stateLabel = "state_label"
        case targetLang = "target_lang"
    }
}

private struct LanguageChangedPayload: Decodable {
    let targetLang: String
    let ready: Bool

    enum CodingKeys: String, CodingKey {
        case targetLang = "target_lang"
        case ready
    }
}

private struct TranscriptUpdatePayload: Decodable {
    let turnGen: UInt64
    let isInput: Bool
    let text: String
    let languageCode: String?
    let finished: Bool

    enum CodingKeys: String, CodingKey {
        case turnGen = "turn_gen"
        case isInput = "is_input"
        case text
        case languageCode = "language_code"
        case finished
    }
}

private struct TurnCompletedPayload: Decodable {
    let turnGen: UInt64
    let turnsCompleted: Int

    enum CodingKeys: String, CodingKey {
        case turnGen = "turn_gen"
        case turnsCompleted = "turns_completed"
    }
}

private struct ScreenLockReleasedPayload: Decodable {
    let state: TransportState
}

private struct ConnectionStatusPayload: Decodable {
    let degraded: Bool
    let message: String
}

private struct ErrorPayload: Decodable {
    let message: String
}

private struct SessionStoppedPayload: Decodable {
    let turnsCompleted: Int

    enum CodingKeys: String, CodingKey {
        case turnsCompleted = "turns_completed"
    }
}

private struct ExternallyTaggedEventEnvelope: Decodable {
    let sessionReady: SessionReadyPayload?
    let stateChanged: StateChangedPayload?
    let languageChanged: LanguageChangedPayload?
    let transcriptUpdate: TranscriptUpdatePayload?
    let turnCompleted: TurnCompletedPayload?
    let screenLockReleased: ScreenLockReleasedPayload?
    let connectionStatus: ConnectionStatusPayload?
    let error: ErrorPayload?
    let sessionStopped: SessionStoppedPayload?

    enum CodingKeys: String, CodingKey {
        case sessionReady = "SessionReady"
        case stateChanged = "StateChanged"
        case languageChanged = "LanguageChanged"
        case transcriptUpdate = "TranscriptUpdate"
        case turnCompleted = "TurnCompleted"
        case screenLockReleased = "ScreenLockReleased"
        case connectionStatus = "ConnectionStatus"
        case error = "Error"
        case sessionStopped = "SessionStopped"
    }

    func toEvent() -> FfiAppEvent? {
        if let p = sessionReady {
            return .sessionReady(targetLang: p.targetLang, route: p.route, aecStatus: p.aecStatus)
        }
        if let p = stateChanged {
            return .stateChanged(state: p.state, stateLabel: p.stateLabel, targetLang: p.targetLang)
        }
        if let p = languageChanged {
            return .languageChanged(targetLang: p.targetLang, ready: p.ready)
        }
        if let p = transcriptUpdate {
            return .transcriptUpdate(
                turnGen: p.turnGen,
                isInput: p.isInput,
                text: p.text,
                languageCode: p.languageCode,
                finished: p.finished
            )
        }
        if let p = turnCompleted {
            return .turnCompleted(turnGen: p.turnGen, turnsCompleted: p.turnsCompleted)
        }
        if let p = screenLockReleased {
            return .screenLockReleased(state: p.state)
        }
        if let p = connectionStatus {
            return .connectionStatus(degraded: p.degraded, message: p.message)
        }
        if let p = error {
            return .error(message: p.message)
        }
        if let p = sessionStopped {
            return .sessionStopped(turnsCompleted: p.turnsCompleted)
        }
        return nil
    }
}

public enum EngineProtocolCodec {
    public static func encodeLine(_ command: EngineCommand) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.withoutEscapingSlashes]
        var data: Data
        switch command {
        case .devices:
            data = try encoder.encode(SimpleCommandPayload(cmd: "devices"))
        case let .start(apiKey, targetLang, inputDevice, monitorSpeakers, pipeline, voice):
            data = try encoder.encode(
                StartCommandPayload(
                    apiKey: apiKey,
                    targetLang: targetLang,
                    inputDevice: inputDevice,
                    monitorSpeakers: monitorSpeakers,
                    voice: voice,
                    pipeline: pipeline
                )
            )
        case .down:
            data = try encoder.encode(SimpleCommandPayload(cmd: "down"))
        case .up:
            data = try encoder.encode(SimpleCommandPayload(cmd: "up"))
        case .lock:
            data = try encoder.encode(SimpleCommandPayload(cmd: "lock"))
        case .stop:
            data = try encoder.encode(SimpleCommandPayload(cmd: "stop"))
        }
        data.append(0x0A)
        return data
    }

    public static func decodeLine(_ line: Data) throws -> EngineIncomingMessage {
        guard String(data: line, encoding: .utf8) != nil else {
            throw EngineProtocolError.invalidUTF8
        }
        let decoder = JSONDecoder()

        if let envelope = try? decoder.decode(DevicesEnvelope.self, from: line) {
            return .devices(envelope.devices)
        }
        if let envelope = try? decoder.decode(FailureEnvelope.self, from: line) {
            return .failure(code: envelope.failure)
        }
        if let eventEnvelope = try? decoder.decode(ExternallyTaggedEventEnvelope.self, from: line),
           let event = eventEnvelope.toEvent()
        {
            return .event(event)
        }

        if (try? JSONSerialization.jsonObject(with: line)) == nil {
            throw EngineProtocolError.malformedLine("invalid_json")
        }
        throw EngineProtocolError.unknownMessage
    }
}

public struct JSONLineBuffer: Sendable {
    private var storage = Data()

    public init() {}

    public mutating func append(_ chunk: Data) -> [Data] {
        guard !chunk.isEmpty else { return [] }
        storage.append(chunk)
        var lines: [Data] = []
        let newlineByte: UInt8 = 0x0A
        let carriageReturnByte: UInt8 = 0x0D

        while let newlineIndex = storage.firstIndex(of: newlineByte) {
            var line = Data(storage[..<newlineIndex])
            let nextStart = storage.index(after: newlineIndex)
            storage.removeSubrange(..<nextStart)
            if line.last == carriageReturnByte {
                line.removeLast()
            }
            if !line.isEmpty {
                lines.append(line)
            }
        }
        return lines
    }

    public mutating func finish() -> Data? {
        guard !storage.isEmpty else { return nil }
        var remaining = storage
        storage.removeAll(keepingCapacity: false)
        if remaining.last == 0x0D {
            remaining.removeLast()
        }
        return remaining.isEmpty ? nil : remaining
    }
}
