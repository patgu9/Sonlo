import Foundation

struct EngineExchange {
    enum Action: Equatable {
        case send(UInt64, EngineCommand)
        case message(EngineIncomingMessage)
        case cancel
    }

    private enum Phase { case hello, querying, starting, preparingVoice, awaitingResult, running, closing, finished }
    private enum Expected { case hello, devices, started, ok, profiles, catalog, runtime, terminalOK, accepted }
    private let personalSession: Bool
    private let taskID: String?
    private var resultDeadline: TimeInterval?
    var finished: Bool { phase == .finished }
    private var phase = Phase.hello
    private var initial: EngineCommand?
    private var pending: [UInt64: (kind: Expected, deadline: TimeInterval)]
    private var lastID: UInt64 = 1
    private var held: EngineCommand?
    private var early: [Action] = []
    private var earlyBytes = 0
    private(set) var started = false
    private var stopped = false

    var deadline: TimeInterval? { (pending.values.map(\.deadline) + [resultDeadline].compactMap { $0 }).min() }

    init(command: EngineCommand, now: TimeInterval) {
        personalSession = command.isPersonalSession
        taskID = command.voiceTaskID
        initial = command
        pending = [1: (.hello, now + 3)]
    }

    mutating func receive(_ line: Data, now: TimeInterval) -> [Action] {
        guard phase != .finished else { return [] }
        if let failure = expire(now: now).first { return [failure] }
        guard let frame = try? EngineFrame.decode(line) else { return fail() }
        switch frame {
        case let .unidentified(code):
            return fail(code == "invalid_command" && phase == .hello ? "engine_incompatible" :
                code == "engine_init_failed" ? code : "engine_protocol_error")
        case let .event(event):
            if personalSession && phase == .closing {
                switch event {
                case .preparingVoice, .sessionReady, .voicePreparationFailed: return []
                default: break
                }
            }
            if case let .personalVoiceTaskResult(result) = event {
                guard phase == .awaitingResult, result.taskID == taskID else { return [] }
                return complete(.event(event))
            }
            if case .sessionStopped = event, phase == .starting || phase == .running {
                stopped = true
            }
            let action = Action.message(.event(event))
            if started { return deliver(action) }
            if phase == .starting {
                earlyBytes += line.count
                guard early.count < 256, earlyBytes <= EngineFrame.maxBytes else { return fail() }
                early.append(action)
            }
            return []
        case let .reply(id, reply):
            guard let request = pending.removeValue(forKey: id) else { return [] }
            if case let .failure(code) = reply { return fail(code) }
            switch (request.kind, reply) {
            case let (.hello, .hello(version, capabilities)):
                guard version == 1, let command = initial,
                      command.requirements.isSubset(of: capabilities) else {
                    return fail("engine_incompatible")
                }
                initial = nil
                phase = .querying
                let expected: Expected
                switch command {
                case let .start(_, _, _, _, _, pipeline, _, _, _, _):
                    guard !personalSession || pipeline == .livePrompt else { return fail("invalid_config") }
                    phase = .starting
                    expected = .started
                case .devices: expected = .devices
                case .catalog: expected = .catalog
                case .renameVoice, .deleteNamed: expected = .terminalOK
                case .personalVoiceList: expected = .profiles
                case .personalVoiceCheck: expected = .runtime
                case .personalVoiceDelete, .personalVoiceCancel: expected = .terminalOK
                case .personalVoiceExtract, .personalVoicePreview: expected = .accepted
                default: return fail()
                }
                return issue(command, expecting: expected, now: now)
            case let (.catalog, .catalog(page)): return complete(.catalog(page))
            case let (.profiles, .personalVoices(profiles)): return complete(.personalVoices(profiles))
            case let (.runtime, .personalVoiceRuntime(status)): return complete(.personalVoiceRuntime(status))
            case (.terminalOK, .ok): return complete(.ok)
            case let (.accepted, .accepted(id)) where id == taskID:
                phase = .awaitingResult
                resultDeadline = now + 35
                return []
            case let (.devices, .devices(snapshot)):
                phase = .finished
                return [.message(.devices(snapshot))]
            case (.started, .started):
                phase = personalSession ? .preparingVoice : .running
                started = true
                if personalSession { held = nil }
                let buffered = early
                early.removeAll()
                var events: [Action] = []
                for event in buffered where !finished { events += deliver(event) }
                guard let held, !stopped else { return events }
                return events + issue(held, expecting: .ok, now: now)
            case (.ok, .ok):
                return []
            default:
                return fail()
            }
        }
    }

    private mutating func deliver(_ action: Action) -> [Action] {
        if phase == .preparingVoice, case let .message(.event(event)) = action {
            switch event {
            case .sessionReady: phase = .running
            case .voicePreparationFailed, .sessionStopped: return complete(.event(event))
            default: break
            }
        }
        return [action]
    }

    private mutating func complete(_ message: EngineIncomingMessage) -> [Action] {
        phase = .finished
        pending.removeAll()
        resultDeadline = nil
        return [.message(message)]
    }

    mutating func control(_ command: EngineCommand, now: TimeInterval) -> [Action] {
        guard phase != .finished, phase != .closing else { return [] }
        if command == .stop || command == .lock {
            initial = nil
            pending.removeAll()
            early.removeAll()
            if phase == .hello {
                phase = .finished
                return [.cancel]
            }
            phase = .closing
            return issue(command, expecting: .ok, now: now)
        }
        if let failure = expire(now: now).first { return [failure] }
        if case let .personalVoiceCancel(id) = command {
            guard id == taskID, phase == .awaitingResult || phase == .querying else { return [] }
            return issue(command, expecting: .ok, now: now)
        }
        if personalSession && phase != .running { return [] }
        switch command {
        case .down, .timedDown: held = command
        case .up: held = nil
        case .setTargetLanguage where phase == .running: break
        default: return fail()
        }
        return phase == .running ? issue(command, expecting: .ok, now: now) : []
    }

    mutating func expire(now: TimeInterval) -> [Action] {
        guard let deadline, now >= deadline else { return [] }
        return fail("engine_timeout")
    }

    mutating func eof(now: TimeInterval) -> [Action] {
        if let failure = expire(now: now).first { return [failure] }
        if !pending.isEmpty || phase == .preparingVoice || phase == .awaitingResult || (phase == .running && !stopped) { return fail() }
        phase = .finished
        return []
    }

    private mutating func issue(_ command: EngineCommand, expecting kind: Expected, now: TimeInterval) -> [Action] {
        guard lastID < UInt64.max else { return fail() }
        lastID += 1
        pending[lastID] = (kind, now + 10)
        return [.send(lastID, command)]
    }

    private mutating func fail(_ code: String = "engine_protocol_error") -> [Action] {
        resultDeadline = nil
        phase = .finished
        pending.removeAll()
        initial = nil
        early.removeAll()
        return [.message(.failure(code: code))]
    }
}

extension EngineCommand {
    var voiceTaskID: String? {
        switch self {
        case let .personalVoiceExtract(id, _, _, _, _), let .personalVoicePreview(id, _, _, _, _, _, _, _, _): id
        default: nil
        }
    }

    var isPersonalSession: Bool {
        if case .start(_, _, _, _, _, _, _, _, _, .some) = self { return true }
        return false
    }

    var requirements: Set<String> {
        if self == .devices { return ["devices"] }
        switch self {
        case .catalog, .renameVoice, .deleteNamed, .personalVoiceExtract, .personalVoicePreview:
            return ["personal_voice", "personal_voice_names_v1"]
        default: break
        }
        if isPersonalSession { return ["session", "pipeline:live-prompt", "personal_voice"] }
        guard case let .start(_, _, _, _, _, pipeline, backup, voice, _, _) = self else { return ["personal_voice"] }
        var required: Set<String> = ["session", "pipeline:\((pipeline ?? .livePrompt).rawValue)"]
        if let backup { required.insert("pipeline:\(backup.rawValue)") }
        if voice != nil { required.insert("voice_name") }
        return required
    }
}

enum EngineFrame {
    static let maxBytes = 1_048_576
    static let hello = Data("{\"id\":1,\"req\":{\"cmd\":\"hello\",\"version\":1}}\n".utf8)

    enum Reply {
        case hello(Int, Set<String>)
        case devices(FfiDeviceSnapshot)
        case catalog(VoiceCatalogPage)
        case personalVoices([PersonalVoiceProfileSummary])
        case personalVoiceRuntime(PersonalVoiceRuntimeStatus)
        case accepted(String)
        case started
        case ok
        case failure(String)
    }

    case reply(UInt64, Reply)
    case event(FfiAppEvent)
    case unidentified(String)

    private struct Header: Decodable { let id: UInt64 }
    private struct Hello: Decodable { let version: Int; let capabilities: Set<String> }

    static func request(_ command: EngineCommand, id: UInt64) throws -> Data {
        var data = Data("{\"id\":\(id),\"req\":".utf8)
        data.append(try EngineProtocolCodec.encodeLine(command).dropLast())
        data.append(contentsOf: "}\n".utf8)
        guard data.count <= 65_537 else { throw EngineTransportError.personalVoiceFailed(code: "name_too_long") }
        return data
    }

    // Foundation merges duplicate keys. Each unquoted colon must survive as one object member.
    private static func memberCount(in data: Data) -> Int {
        var count = 0
        var quoted = false
        var escaped = false
        for byte in data {
            if escaped {
                escaped = false
            } else if quoted && byte == 0x5C {
                escaped = true
            } else if byte == 0x22 {
                quoted.toggle()
            } else if !quoted && byte == 0x3A {
                count += 1
            }
        }
        return count
    }

    private static func decodedMemberCount(_ value: Any) -> Int {
        if let object = value as? [String: Any] {
            return object.values.reduce(object.count) { $0 + decodedMemberCount($1) }
        }
        if let array = value as? [Any] {
            return array.reduce(0) { $0 + decodedMemberCount($1) }
        }
        return 0
    }

    static func decode(_ data: Data) throws -> EngineFrame {
        let invalid = EngineProtocolError.unknownMessage
        guard data.count <= maxBytes, String(data: data, encoding: .utf8) != nil,
              let object = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              memberCount(in: data) == decodedMemberCount(object) else { throw invalid }
        if object.count == 1 {
            if let code = object["failure"] as? String, ["invalid_command", "engine_init_failed"].contains(code) {
                return .unidentified(code)
            }
            guard case let .event(event) = try EngineProtocolCodec.decodeLine(data) else { throw invalid }
            return .event(event)
        }
        let decoder = JSONDecoder()
        guard object.count == 2, let id = try? decoder.decode(Header.self, from: data).id, id > 0,
              let body = object["reply"] as? [String: Any], body.count == 1,
              let (tag, value) = body.first else { throw invalid }
        if tag == "failure" {
            guard let code = value as? String, [
                "already_running", "not_running", "invalid_config", "runtime_error", "audio_error",
                "engine_incompatible", "engine_init_failed", "invalid_command",
                "session_active", "consent_required", "too_short", "too_long", "clipping_detected",
                "excessive_noise", "insufficient_speech", "overlapping_speakers", "no_clean_segment",
                "runtime_unavailable", "invalid_manifest", "incompatible_runtime", "invalid_runtime_path",
                "invalid_interpreter", "size_mismatch", "checksum_mismatch", "profile_failed", "invalid_recording",
                "profile_key_required", "catalog_changed", "catalog_unreadable", "cleanup_pending", "name_empty", "name_duplicate",
                "invalid_sample", "invalid_key", "preview_failed", "lease_failed", "worker_failed", "timeout",
                "cancelled", "step_timeout", "buffer_overflow", "sustained_overload", "invalid_wav",
            ].contains(code) else { throw invalid }
            return .reply(id, .failure(code))
        }
        if tag == "personal_voices", let list = value as? [Any] {
            let profiles = try decoder.decode([PersonalVoiceProfileSummary].self, from: JSONSerialization.data(withJSONObject: list))
            return .reply(id, .personalVoices(profiles))
        }
        guard let payload = value as? [String: Any] else { throw invalid }
        switch tag {
        case "personal_voice_catalog":
            return .reply(id, .catalog(try decoder.decode(VoiceCatalogPage.self,
                from: JSONSerialization.data(withJSONObject: payload))))
        case "personal_voice_runtime":
            let status = try decoder.decode(PersonalVoiceRuntimeStatus.self, from: JSONSerialization.data(withJSONObject: payload))
            return .reply(id, .personalVoiceRuntime(status))
        case "accepted" where payload.count == 1:
            guard let task = payload["task_id"] as? String else { throw invalid }
            return .reply(id, .accepted(task))
        case "ok" where payload.isEmpty: return .reply(id, .ok)
        case "started" where payload.isEmpty: return .reply(id, .started)
        case "hello" where payload.count == 2:
            let hello = try decoder.decode(Hello.self, from: JSONSerialization.data(withJSONObject: payload))
            return .reply(id, .hello(hello.version, hello.capabilities))
        case "devices":
            let snapshot = try decoder.decode(FfiDeviceSnapshot.self, from: JSONSerialization.data(withJSONObject: payload))
            return .reply(id, .devices(snapshot))
        default: throw invalid
        }
    }
}
