import Foundation

struct EngineExchange {
    enum Action: Equatable {
        case send(UInt64, EngineCommand)
        case message(EngineIncomingMessage)
        case cancel
    }

    private enum Phase { case hello, devices, starting, running, closing, finished }
    private enum Expected { case hello, devices, started, ok }
    private var phase = Phase.hello
    private var initial: EngineCommand?
    private var pending: [UInt64: (kind: Expected, deadline: TimeInterval)]
    private var lastID: UInt64 = 1
    private var held: EngineCommand?
    private var early: [Action] = []
    private var earlyBytes = 0
    private(set) var started = false
    private var stopped = false

    var deadline: TimeInterval? { pending.values.map(\.deadline).min() }

    init(command: EngineCommand, now: TimeInterval) {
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
            if case .sessionStopped = event, phase == .starting || phase == .running {
                stopped = true
            }
            let action = Action.message(.event(event))
            if started { return [action] }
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
                phase = command == .devices ? .devices : .starting
                return issue(command, expecting: phase == .devices ? .devices : .started, now: now)
            case let (.devices, .devices(snapshot)):
                phase = .finished
                return [.message(.devices(snapshot))]
            case (.started, .started):
                phase = .running
                started = true
                let events = early
                early.removeAll()
                guard let held, !stopped else { return events }
                return events + issue(held, expecting: .ok, now: now)
            case (.ok, .ok):
                return []
            default:
                return fail()
            }
        }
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
        if !pending.isEmpty || (phase == .running && !stopped) { return fail() }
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
        phase = .finished
        pending.removeAll()
        initial = nil
        early.removeAll()
        return [.message(.failure(code: code))]
    }
}

private extension EngineCommand {
    var requirements: Set<String> {
        guard case let .start(_, _, _, _, _, pipeline, backup, voice, _, _) = self else { return ["devices"] }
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
            ].contains(code) else { throw invalid }
            return .reply(id, .failure(code))
        }
        guard let payload = value as? [String: Any] else { throw invalid }
        switch tag {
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
