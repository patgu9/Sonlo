import Foundation

public enum FfiPlatform: String, Codable, Equatable, Sendable {
    case macOs = "mac_os"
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
    case offlineMuted = "OfflineMuted"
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
        case .offlineMuted:
            return "连接中断（已静音）"
        case .passthroughIdle:
            return "已静音（重新按键可发原声）"
        case .passthroughLive:
            return "原声直通（未翻译）"
        }
    }

    public var isSessionActive: Bool {
        self != .disconnected
    }

    public var isLiveSpeaking: Bool {
        switch self {
        case .translating, .tail, .passthroughLive:
            return true
        case .disconnected, .connecting, .ready, .offlineMuted, .passthroughIdle:
            return false
        }
    }
}

public struct FfiAudioDevice: Codable, Equatable, Identifiable, Sendable, CustomDebugStringConvertible {
    public var debugDescription: String { "FfiAudioDevice(<redacted>)" }

    public let uid: String
    public let name: String
    public let uidReliable: Bool?
    public let isDefault: Bool

    public var id: String { uid }

    public init(uid: String, name: String, isDefault: Bool, uidReliable: Bool? = nil) {
        self.uidReliable = uidReliable
        self.uid = uid
        self.name = name
        self.isDefault = isDefault
    }

    enum CodingKeys: String, CodingKey {
        case uid
        case name
        case uidReliable = "uid_reliable"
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

public enum DeviceReason: String, Decodable, Sendable {
    case inputLost = "input_lost"
    case defaultChanged = "default_changed"
    case loopback
    case writerLost = "writer_lost"
    case restored
}

public struct ConfirmedConfiguration: Equatable, Sendable, Decodable {
    public let pipeline: TranslationModel
    public let modelID: String
    public let inputDevice: String?
    public let monitorSpeakers: Bool
    public let voice: GeminiVoice?
    public let personalVoiceID: String?
    public let personalVoiceStepMs: UInt16?

    public init(pipeline: TranslationModel, modelID: String, inputDevice: String?, monitorSpeakers: Bool,
                voice: GeminiVoice?, personalVoiceID: String? = nil, personalVoiceStepMs: UInt16? = nil) {
        self.pipeline = pipeline
        self.modelID = modelID
        self.inputDevice = inputDevice
        self.monitorSpeakers = monitorSpeakers
        self.voice = voice
        self.personalVoiceID = personalVoiceID
        self.personalVoiceStepMs = personalVoiceStepMs
    }

    enum CodingKeys: String, CodingKey {
        case pipeline
        case personalVoiceID = "personal_voice_id"
        case personalVoiceStepMs = "personal_voice_step_ms"
        case modelID = "model_id"
        case inputDevice = "input_device"
        case monitorSpeakers = "monitor_speakers"
        case voice = "voice_name"
    }

    public init(from decoder: Decoder) throws {
        let fields = try decoder.container(keyedBy: CodingKeys.self)
        personalVoiceID = try fields.decodeIfPresent(String.self, forKey: .personalVoiceID)
        personalVoiceStepMs = try fields.decodeIfPresent(UInt16.self, forKey: .personalVoiceStepMs)
        let rawPipeline = try fields.decode(String.self, forKey: .pipeline)
        modelID = try fields.decode(String.self, forKey: .modelID)
        let device = try fields.decode(String?.self, forKey: .inputDevice)
        inputDevice = device?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == true ? nil : device
        monitorSpeakers = try fields.decode(Bool.self, forKey: .monitorSpeakers)
        guard let pipeline = TranslationModel(rawValue: rawPipeline),
              !modelID.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { throw EngineProtocolError.unknownMessage }
        self.pipeline = pipeline
        if let name = try fields.decode(String?.self, forKey: .voice) {
            guard let voice = GeminiVoice(name) else { throw EngineProtocolError.unknownMessage }
            self.voice = voice
        } else {
            voice = nil
        }
    }
}

public enum FfiAppEvent: Equatable, Sendable, CustomDebugStringConvertible {
    public var debugDescription: String { "FfiAppEvent(<redacted>)" }

    case preparingVoice(stepMs: UInt16)
    case voicePreparationFailed(code: String, message: String)
    case voiceTurnFaulted(turnGen: UInt64, reason: String, activeTier: UInt16, recommendedTier: UInt16?)
    case voiceWorkerFailed(code: String, message: String)
    case personalVoiceTaskResult(PersonalVoiceTaskResult)
    case sessionReady(targetLang: String, route: String, aecStatus: String,
                      confirmed: ConfirmedConfiguration? = nil, liveLanguage: Bool = false)
    case languageSwitchResult(requestID: UInt64, targetLang: String, status: String, throughTurnGen: UInt64)
    case stateChanged(state: TransportState, stateLabel: String, targetLang: String)
    case languageChanged(targetLang: String, ready: Bool)
    case transcriptUpdate(turnGen: UInt64, isInput: Bool, text: String, languageCode: String?, finished: Bool)
    case turnCompleted(turnGen: UInt64, turnsCompleted: Int)
    case deviceStatusChanged(reason: DeviceReason, state: TransportState)
    case screenLockReleased(state: TransportState)
    case connectionStatus(degraded: Bool, message: String)
    case error(message: String)
    case sessionStopped(turnsCompleted: Int)
}

public enum EngineIncomingMessage: Equatable, Sendable, CustomDebugStringConvertible {
    public var debugDescription: String { "EngineIncomingMessage(<redacted>)" }

    case catalog(VoiceCatalogPage)
    case personalVoices([PersonalVoiceProfileSummary])
    case personalVoiceRuntime(PersonalVoiceRuntimeStatus)
    case accepted(taskID: String)
    case ok
    case devices(FfiDeviceSnapshot)
    case event(FfiAppEvent)
    case failure(code: String)
}

enum PttTiming {
    static let flag = ProcessInfo.processInfo.environment["SONLO_PTT_TIMING"]

    static func down(flag: String?, now: () -> UInt64) -> EngineCommand {
        flag == "1" ? .timedDown(now()) : .down
    }
}

public enum EngineCommand: Equatable, Sendable, CustomDebugStringConvertible {
    case setTargetLanguage(requestID: UInt64, targetLang: String)
    case devices
    case start(apiKey: String, targetLang: String, inputDevice: String? = nil, inputDeviceUID: String? = nil,
               monitorSpeakers: Bool, pipeline: TranslationModel? = nil, backupPipeline: TranslationModel? = nil,
               voice: GeminiVoice? = nil, allowOfflinePassthrough: Bool = false,
               personalVoice: PersonalVoiceStartConfiguration? = nil)
    case catalog(dir: String?, profileKeySecret: String?, cursor: VoiceCursor?)
    case renameVoice(dir: String?, profileKeySecret: String, id: String, revision: String, name: String)
    case deleteNamed(dir: String?, profileKeySecret: String, id: String, revision: String)
    case personalVoiceList(profileDir: String? = nil)
    case personalVoiceCheck(runtimeDir: String? = nil)
    case personalVoiceExtract(taskID: String, consentConfirmed: Bool, profileKeySecret: String,
                              runtimeDir: String? = nil, profileDir: String? = nil)
    case personalVoicePreview(taskID: String, sampleID: String, sampleDir: String? = nil, profileID: String,
                              profileVersion: UInt16, stepMs: UInt16, profileKeySecret: String,
                              runtimeDir: String? = nil, profileDir: String? = nil)
    case personalVoiceCancel(taskID: String)
    case personalVoiceDelete(profileID: String, profileDir: String? = nil)
    case down
    case timedDown(UInt64)
    case up
    case lock
    case stop

    public var debugDescription: String {
        switch self {
        case .catalog, .renameVoice, .deleteNamed, .personalVoiceList, .personalVoiceCheck, .personalVoiceExtract, .personalVoicePreview,
             .personalVoiceCancel, .personalVoiceDelete:
            return "EngineCommand.personalVoice(<redacted>)"
        case .setTargetLanguage:
            return "EngineCommand.setTargetLanguage"
        case .devices:
            return "EngineCommand.devices"
        case .start:
            return "EngineCommand.start(apiKey: <redacted>)"
        case .down, .timedDown:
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

public enum EngineProtocolError: Error, Equatable, Sendable, CustomDebugStringConvertible {
    public var debugDescription: String { "EngineProtocolError(<redacted>)" }

    case invalidUTF8
    case malformedLine(String)
    case unknownMessage
}

private struct TimedDownPayload: Encodable {
    let cmd = "down"
    let t0_uptime_raw_ns: UInt64
}

private struct SimpleCommandPayload: Encodable {
    let cmd: String
}

private struct LanguageCommandPayload: Encodable {
    let cmd = "set_target_language"
    let requestID: UInt64
    let targetLang: String

    enum CodingKeys: String, CodingKey {
        case cmd
        case requestID = "request_id"
        case targetLang = "target_lang"
    }
}

struct StartCommandPayload: Encodable, CustomDebugStringConvertible {
    let cmd: String = "start"
    let apiKey: String
    let targetLang: String
    var inputDevice: String? = nil
    var inputDeviceUID: String? = nil
    let monitorSpeakers: Bool
    var allowOfflinePassthrough = false
    var voice: GeminiVoice? = nil
    let pipeline: TranslationModel?
    var backupPipeline: TranslationModel? = nil
    var personalVoice: PersonalVoiceStartConfiguration? = nil

    var debugDescription: String {
        "StartCommandPayload(apiKey: <redacted>)"
    }

    enum CodingKeys: String, CodingKey {
        case cmd
        case personalVoice = "personal_voice"
        case apiKey = "api_key"
        case targetLang = "target_lang"
        case inputDevice = "input_device"
        case inputDeviceUID = "input_device_uid"
        case pipeline
        case backupPipeline = "backup_pipeline"
        case allowOfflinePassthrough = "allow_offline_passthrough"
        case voice = "voice_name"
        case monitorSpeakers = "monitor_speakers"
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(cmd, forKey: .cmd)
        try container.encode(apiKey, forKey: .apiKey)
        try container.encode(targetLang, forKey: .targetLang)
        if let personalVoice {
            guard pipeline == .livePrompt else { throw EngineProtocolError.unknownMessage }
            try container.encode(personalVoice, forKey: .personalVoice)
            try container.encode(pipeline?.rawValue, forKey: .pipeline)
            try container.encodeIfPresent(inputDevice, forKey: .inputDevice)
            try container.encodeIfPresent(inputDeviceUID, forKey: .inputDeviceUID)
            if monitorSpeakers { try container.encode(true, forKey: .monitorSpeakers) }
            if allowOfflinePassthrough { try container.encode(true, forKey: .allowOfflinePassthrough) }
            return
        }
        // Always emit explicit null when inputDevice is nil per helper protocol.
        try container.encode(inputDevice, forKey: .inputDevice)
        try container.encode(inputDeviceUID, forKey: .inputDeviceUID)
        try container.encode(allowOfflinePassthrough, forKey: .allowOfflinePassthrough)
        try container.encodeIfPresent(voice?.name, forKey: .voice)
        try container.encodeIfPresent(pipeline?.rawValue, forKey: .pipeline)
        try container.encodeIfPresent(backupPipeline?.rawValue, forKey: .backupPipeline)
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
    let liveLanguage: Bool?
    let targetLang: String
    let route: String
    let aecStatus: String
    let confirmed: ConfirmedConfiguration?

    enum CodingKeys: String, CodingKey {
        case targetLang = "target_lang"
        case route
        case aecStatus = "aec_status"
        case confirmed
        case liveLanguage = "live_language"
    }
}

private struct LanguageSwitchPayload: Decodable {
    let requestID: UInt64
    let targetLang: String
    let status: String
    let throughTurnGen: UInt64

    enum CodingKeys: String, CodingKey {
        case requestID = "request_id"
        case targetLang = "target_lang"
        case status
        case throughTurnGen = "through_turn_gen"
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

private struct DeviceStatusPayload: Decodable {
    let reason: DeviceReason
    let state: TransportState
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
    struct Preparing: Decodable { let step_ms: UInt16 }
    struct Failure: Decodable { let code: String; let message: String }
    struct Fault: Decodable {
        let turn_gen: UInt64
        let reason: String
        let active_tier: UInt16
        let recommended_tier: UInt16?
    }
    let preparing: Preparing?
    let preparationFailed: Failure?
    let fault: Fault?
    let workerFailed: Failure?
    let result: PersonalVoiceTaskResult?
    let languageSwitchResult: LanguageSwitchPayload?
    let sessionReady: SessionReadyPayload?
    let stateChanged: StateChangedPayload?
    let languageChanged: LanguageChangedPayload?
    let transcriptUpdate: TranscriptUpdatePayload?
    let turnCompleted: TurnCompletedPayload?
    let deviceStatusChanged: DeviceStatusPayload?
    let screenLockReleased: ScreenLockReleasedPayload?
    let connectionStatus: ConnectionStatusPayload?
    let error: ErrorPayload?
    let sessionStopped: SessionStoppedPayload?

    enum CodingKeys: String, CodingKey {
        case preparing = "PreparingVoice"
        case preparationFailed = "VoicePreparationFailed"
        case fault = "VoiceTurnFaulted"
        case workerFailed = "VoiceWorkerFailed"
        case result = "PersonalVoiceTaskResult"
        case sessionReady = "SessionReady"
        case languageSwitchResult = "LanguageSwitchResult"
        case stateChanged = "StateChanged"
        case languageChanged = "LanguageChanged"
        case transcriptUpdate = "TranscriptUpdate"
        case turnCompleted = "TurnCompleted"
        case deviceStatusChanged = "DeviceStatusChanged"
        case screenLockReleased = "ScreenLockReleased"
        case connectionStatus = "ConnectionStatus"
        case error = "Error"
        case sessionStopped = "SessionStopped"
    }

    func toEvent() -> FfiAppEvent? {
        if let preparing { return .preparingVoice(stepMs: preparing.step_ms) }
        if let p = preparationFailed { return .voicePreparationFailed(code: p.code, message: p.message) }
        if let p = fault {
            return .voiceTurnFaulted(turnGen: p.turn_gen, reason: p.reason, activeTier: p.active_tier,
                                    recommendedTier: p.recommended_tier)
        }
        if let p = workerFailed { return .voiceWorkerFailed(code: p.code, message: p.message) }
        if let result { return .personalVoiceTaskResult(result) }
        if let p = sessionReady {
            return .sessionReady(targetLang: p.targetLang, route: p.route, aecStatus: p.aecStatus, confirmed: p.confirmed,
                                 liveLanguage: p.liveLanguage == true)
        }
        if let p = languageSwitchResult {
            return .languageSwitchResult(requestID: p.requestID, targetLang: p.targetLang, status: p.status,
                                         throughTurnGen: p.throughTurnGen)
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
        if let p = deviceStatusChanged {
            return .deviceStatusChanged(reason: p.reason, state: p.state)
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
        case let .catalog(dir, key, cursor):
            var fields: [String: Any] = ["cmd": "personal_voice_catalog"]
            fields["profile_dir"] = dir
            fields["profile_key"] = key
            if let cursor { fields["cursor"] = ["revision": cursor.revision, "offset": cursor.offset] }
            data = try JSONSerialization.data(withJSONObject: fields)
        case let .renameVoice(dir, key, id, revision, name):
            data = try encoder.encode(["cmd": "personal_voice_rename", "profile_key": key, "profile_dir": dir,
                "profile_id": id, "expected_revision": revision, "display_name": name].compactMapValues { $0 })
        case let .deleteNamed(dir, key, id, revision):
            data = try encoder.encode(["cmd": "personal_voice_delete_named", "profile_key": key, "profile_dir": dir,
                "profile_id": id, "expected_revision": revision].compactMapValues { $0 })
        case let .personalVoiceList(dir):
            data = try encoder.encode(["cmd": "personal_voice_list", "profile_dir": dir].compactMapValues { $0 })
        case let .personalVoiceCheck(dir):
            data = try encoder.encode(["cmd": "personal_voice_check", "runtime_dir": dir].compactMapValues { $0 })
        case let .personalVoiceCancel(id):
            data = try encoder.encode(["cmd": "personal_voice_cancel", "task_id": id])
        case let .personalVoiceDelete(id, dir):
            data = try encoder.encode(["cmd": "personal_voice_delete", "profile_id": id, "profile_dir": dir].compactMapValues { $0 })
        case let .personalVoiceExtract(id, consent, key, runtime, root):
            var fields: [String: Any] = ["cmd": "personal_voice_extract", "task_id": id,
                                         "consent_confirmed": consent, "profile_key": key]
            fields["runtime_dir"] = runtime
            fields["profile_dir"] = root
            data = try JSONSerialization.data(withJSONObject: fields, options: .withoutEscapingSlashes)
        case let .personalVoicePreview(id, sample, dir, profile, version, step, key, runtime, root):
            var fields: [String: Any] = ["cmd": "personal_voice_preview", "task_id": id, "sample_id": sample,
                                         "profile_id": profile, "profile_version": version, "step_ms": step, "profile_key": key]
            fields["sample_dir"] = dir
            fields["runtime_dir"] = runtime
            fields["profile_dir"] = root
            data = try JSONSerialization.data(withJSONObject: fields, options: .withoutEscapingSlashes)
        case let .setTargetLanguage(requestID, targetLang):
            data = try encoder.encode(LanguageCommandPayload(requestID: requestID, targetLang: targetLang))
        case .devices:
            data = try encoder.encode(SimpleCommandPayload(cmd: "devices"))
        case let .start(apiKey, targetLang, inputDevice, inputDeviceUID, monitorSpeakers, pipeline,
                        backupPipeline, voice, allowOfflinePassthrough, personalVoice):
            data = try encoder.encode(
                StartCommandPayload(
                    apiKey: apiKey,
                    targetLang: targetLang,
                    inputDevice: inputDevice,
                    inputDeviceUID: inputDeviceUID,
                    monitorSpeakers: monitorSpeakers,
                    allowOfflinePassthrough: allowOfflinePassthrough,
                    voice: voice,
                    pipeline: pipeline,
                    backupPipeline: backupPipeline,
                    personalVoice: personalVoice
                )
            )
        case let .timedDown(raw):
            data = try encoder.encode(TimedDownPayload(t0_uptime_raw_ns: raw))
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

    static func decodeLargeTranscript(_ line: Data) -> FfiAppEvent? {
        guard String(data: line, encoding: .utf8) != nil,
              let fields = try? JSONDecoder().decode([String: TranscriptUpdatePayload].self, from: line),
              fields.count == 1, let payload = fields["TranscriptUpdate"] else { return nil }
        return .transcriptUpdate(turnGen: payload.turnGen, isInput: payload.isInput, text: payload.text,
                                 languageCode: payload.languageCode, finished: payload.finished)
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
    static let stdoutLimit = 65_536
    private static let replyPrefixes = [Data(#"{"id":"#.utf8), Data(#"{"reply":"#.utf8)]
    static let transcriptPrefix = Data(#"{"TranscriptUpdate":"#.utf8)
    private let limit: Int
    private var storage = Data()
    private var discarding = false

    public init() { self.init(limit: Self.stdoutLimit) }

    init(limit: Int) { self.limit = limit }

    public mutating func append(_ chunk: Data) -> [Data] {
        append(chunk, oversized: {})
    }

    mutating func append(_ chunk: Data, oversized: () -> Void) -> [Data] {
        var lines: [Data] = []
        var remaining = chunk[...]
        while !remaining.isEmpty {
            let end = remaining.firstIndex(of: 0x0A) ?? remaining.endIndex
            let part = remaining[..<end]
            if !discarding {
                if part.count > limit - storage.count && !canExtendFrame(with: part) {
                    storage = Data()
                    discarding = true
                    oversized()
                } else {
                    storage.append(part)
                }
            }
            guard end != remaining.endIndex else { break }
            if let line = finish() { lines.append(line) }
            remaining = remaining[remaining.index(after: end)...]
        }
        return lines
    }

    private func canExtendFrame(with part: Data) -> Bool {
        guard limit == Self.stdoutLimit, part.count <= 1_048_576 - storage.count else { return false }
        if storage.count > limit { return true }
        return (Self.replyPrefixes + [Self.transcriptPrefix]).contains { prefix in
            if storage.count >= prefix.count { return storage.starts(with: prefix) }
            return prefix.starts(with: storage) && part.starts(with: prefix.dropFirst(storage.count))
        }
    }

    public mutating func finish() -> Data? {
        discarding = false
        if storage.last == 0x0D { storage.removeLast() }
        defer { storage = Data() }
        return storage.isEmpty ? nil : storage
    }
}

public enum PersonalVoiceStepTier: UInt16, Codable, Equatable, Hashable, Sendable, CaseIterable {
    case lowLatency160 = 160
    case steady200 = 200
    public var label: String {
        self == .lowLatency160 ? "160 ms · 低延迟（默认）" : "200 ms · 稳态"
    }
    public static let defaultTier: Self = .lowLatency160
}

public struct PersonalVoiceStartConfiguration: Encodable, Equatable, Sendable, CustomDebugStringConvertible {
    public let profileID: String
    public let profileVersion: UInt16
    public let stepMs: UInt16
    public let profileKeySecret: String
    public var runtimeDir: String? = nil
    public var profileDir: String? = nil
    public var debugDescription: String { "PersonalVoiceStartConfiguration(<redacted>)" }

    public init(profileID: String, profileVersion: UInt16, stepMs: UInt16, profileKeySecret: String,
                runtimeDir: String? = nil, profileDir: String? = nil) {
        self.profileID = profileID
        self.profileVersion = profileVersion
        self.stepMs = stepMs
        self.profileKeySecret = profileKeySecret
        self.runtimeDir = runtimeDir
        self.profileDir = profileDir
    }

    enum CodingKeys: String, CodingKey {
        case profileID = "profile_id"
        case profileVersion = "profile_version"
        case stepMs = "step_ms"
        case profileKeySecret = "profile_key"
        case runtimeDir = "runtime_dir"
        case profileDir = "profile_dir"
    }
}

public struct PersonalVoiceProfileSummary: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let formatVersion: UInt16
    public let createdAtUnix: UInt64

    enum CodingKeys: String, CodingKey {
        case id
        case formatVersion = "format_version"
        case createdAtUnix = "created_at_unix"
    }
}

public struct PersonalVoiceRuntimeStatus: Codable, Equatable, Sendable {
    public let ready: Bool
    public let errorCode: String?
    public let expectedDir: String
    public let modelVersion: String?

    enum CodingKeys: String, CodingKey {
        case ready
        case errorCode = "error_code"
        case expectedDir = "expected_dir"
        case modelVersion = "model_version"
    }
}

public struct PersonalVoiceTaskResult: Codable, Equatable, Sendable {
    public let taskID: String
    public let ok: Bool
    public let profile: PersonalVoiceProfileSummary?
    public let errorCode: String?
    public let previewArtifactID: String?
    public let durationMs: UInt32?

    enum CodingKeys: String, CodingKey {
        case taskID = "task_id"
        case ok
        case profile
        case errorCode = "error_code"
        case previewArtifactID = "preview_artifact_id"
        case durationMs = "duration_ms"
    }
}

public struct VoiceCursor: Codable, Equatable, Sendable {
    let revision: String
    let offset: Int
}

public struct NamedVoice: Decodable, Equatable, Sendable, Identifiable, CustomDebugStringConvertible {
    let summary: PersonalVoiceProfileSummary
    let name: String
    public var id: String { summary.id }
    public var debugDescription: String { "NamedVoice(<redacted>)" }

    init(summary: PersonalVoiceProfileSummary, name: String) {
        self.summary = summary
        self.name = name
    }

    enum CodingKeys: String, CodingKey { case name = "display_name" }
    public init(from decoder: Decoder) throws {
        summary = try PersonalVoiceProfileSummary(from: decoder)
        name = try decoder.container(keyedBy: CodingKeys.self).decode(String.self, forKey: .name)
    }
}

public struct VoiceCatalogPage: Decodable, Equatable, Sendable, CustomDebugStringConvertible {
    let revision: String
    let rows: [NamedVoice]
    let next_cursor: VoiceCursor?
    let can_create_key: Bool?
    public var debugDescription: String { "VoiceCatalogPage(<redacted>)" }
}
