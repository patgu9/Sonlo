import Foundation
import Testing
@testable import SonloMacCore

struct EngineExchangeTests {
    private func fixture(_ key: String) throws -> Data {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { root.deleteLastPathComponent() }
        let data = try Data(contentsOf: root.appendingPathComponent("tests/fixtures/engine-ipc/v1.json"))
        let examples = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
        return try JSONSerialization.data(withJSONObject: try #require(examples[key]))
    }

    private let start = EngineCommand.start(
        apiKey: "fixture", targetLang: "en", inputDeviceUID: "USB", monitorSpeakers: true,
        pipeline: .liveTranslate, voice: GeminiVoice("Novel")
    )
    private let timeout = EngineExchange.Action.message(.failure(code: "engine_timeout"))
    private let invalid = EngineExchange.Action.message(.failure(code: "engine_protocol_error"))
    private let incompatible = EngineExchange.Action.message(.failure(code: "engine_incompatible"))
    private let early = Data(#"{"SessionReady":{"target_lang":"en","route":"USB","aec_status":"active"}}"#.utf8)

    /// [TC-MAC-601]
    @Test func devices_deadlines_matchOnceAndAllowFreshAttempt() throws {
        let hello = try fixture("compatible")
        let snapshot = try fixture("snapshot")
        let unrelated = try fixture("failure")
        for time in [3.0, 3.001] {
            var exchange = EngineExchange(command: .devices, now: 0)
            let result = exchange.receive(hello, now: time)
            #expect(result == [timeout])
            let late = exchange.receive(hello, now: time + 1)
            #expect(late.isEmpty)
        }
        for time in [12.5, 12.499, 12.501] {
            var exchange = EngineExchange(command: .devices, now: 0)
            let request = exchange.receive(hello, now: 2.5)
            #expect(request == [.send(2, .devices)])
            let wrong = exchange.receive(unrelated, now: 4)
            #expect(wrong.isEmpty)
            let result = exchange.receive(snapshot, now: time)
            if time < 12.5 {
                guard case let .message(.devices(value)) = result.first else {
                    Issue.record("Missing device snapshot")
                    continue
                }
                #expect(value.physicalMics.first?.uid == "mic-1")
            } else {
                #expect(result == [timeout])
            }
            let duplicate = exchange.receive(snapshot, now: 14)
            #expect(duplicate.isEmpty)
        }
    }

    /// [TC-MAC-602]
    @Test func handshake_capabilities_gateSensitiveCommand() throws {
        for raw in [
            #"{"failure":"invalid_command"}"#,
            #"{"id":1,"reply":{"hello":{"version":2,"capabilities":["session","pipeline:live-translate","voice_name"]}}}"#,
            #"{"id":1,"reply":{"hello":{"version":1,"capabilities":["session","pipeline:live-translate"]}}}"#,
            #"{"id":1,"reply":{"hello":{"version":1,"capabilities":["session","voice_name","pipeline:live-prompt"]}}}"#,
            #"{"id":1,"reply":{"hello":{"version":1,"capabilities":["voice_name","pipeline:live-translate"]}}}"#,
        ] {
            var exchange = EngineExchange(command: start, now: 0)
            let result = exchange.receive(Data(raw.utf8), now: 1)
            #expect(result == [incompatible])
        }
        let command = EngineCommand.start(apiKey: "fixture", targetLang: "en", inputDeviceUID: nil, monitorSpeakers: false)
        var exchange = EngineExchange(command: command, now: 0)
        let raw = #"{"id":1,"reply":{"hello":{"version":1,"capabilities":["session","pipeline:live-prompt","new"]}}}"#
        let actions = exchange.receive(Data(raw.utf8), now: 1)
        #expect(actions == [.send(2, command)])
    }

    /// [TC-MAC-603]
    @Test func start_earlyEventsAndKeys_waitForMatchingStarted() throws {
        let hello = try fixture("compatible")
        let started = try fixture("started")
        for held in [true, false] {
            var exchange = EngineExchange(command: start, now: 0)
            let down = exchange.control(.down, now: 0)
            #expect(down.isEmpty)
            let send = exchange.receive(hello, now: 1)
            #expect(send == [.send(2, start)])
            if !held {
                let up = exchange.control(.up, now: 1)
                #expect(up.isEmpty)
            }
            let buffered = exchange.receive(early, now: 1)
            #expect(buffered.isEmpty)
            let result = exchange.receive(started, now: 2)
            let event = EngineExchange.Action.message(.event(
                .sessionReady(targetLang: "en", route: "USB", aecStatus: "active")
            ))
            #expect(result == (held ? [event, .send(3, .down)] : [event]))
            if held {
                let release = exchange.control(.up, now: 3)
                #expect(release == [.send(4, .up)])
                let ack = exchange.receive(Data(#"{"id":4,"reply":{"ok":{}}}"#.utf8), now: 4)
                #expect(ack.isEmpty)
                let limit = exchange.expire(now: 12)
                #expect(limit == [timeout])
            }
        }
        for command in [EngineCommand.lock, .stop] {
            var pending = EngineExchange(command: start, now: 0)
            let cancel = pending.control(command, now: 0)
            #expect(cancel == [.cancel])
            let late = pending.receive(hello, now: 1)
            #expect(late.isEmpty)
            var sent = EngineExchange(command: start, now: 0)
            _ = sent.receive(hello, now: 1)
            let close = sent.control(command, now: 1)
            #expect(close == [.send(3, command)])
            let ignored = sent.receive(started, now: 2)
            #expect(ignored.isEmpty)
        }
    }

    /// [TC-MAC-613]
    @Test func start_bufferedStop_preventsDelayedDownAndEndsCleanly() throws {
        var exchange = EngineExchange(command: start, now: 0)
        _ = exchange.receive(try fixture("compatible"), now: 1)
        let down = exchange.control(.down, now: 1)
        #expect(down.isEmpty)
        let stopped = Data(#"{"SessionStopped":{"turns_completed":1}}"#.utf8)
        let buffered = exchange.receive(stopped, now: 1)
        #expect(buffered.isEmpty)
        let actions = exchange.receive(try fixture("started"), now: 2)
        #expect(actions == [.message(.event(.sessionStopped(turnsCompleted: 1)))])
        #expect(exchange.deadline == nil)
        let end = exchange.eof(now: 3)
        #expect(end.isEmpty)
    }

    /// [TC-MAC-609]
    @Test func start_eventFlood_failsWithoutPublishingEarlyEvents() throws {
        var exchange = EngineExchange(command: start, now: 0)
        _ = exchange.receive(try fixture("compatible"), now: 1)
        var actions: [EngineExchange.Action] = []
        for _ in 0..<1024 {
            actions += exchange.receive(early, now: 2)
        }
        #expect(actions == [invalid])
    }

    /// [TC-MAC-610]
    @Test func handshake_duplicateMembers_areRejectedBeforeStart() throws {
        let payload = #"{"version":1,"capabilities":["session","pipeline:live-translate","voice_name"]}"#
        for raw in [
            #"{"id":1,"id":1,"reply":{"hello":\#(payload)}}"#,
            #"{"id":1,"reply":{"hello":\#(payload),"hello":\#(payload)}}"#,
            #"{"id":1,"reply":{"hello":{"version":2,"version":1,"capabilities":["session","pipeline:live-translate","voice_name"]}}}"#,
        ] {
            var exchange = EngineExchange(command: start, now: 0)
            let actions = exchange.receive(Data(raw.utf8), now: 1)
            #expect(actions == [invalid])
        }
    }

    /// [TC-MAC-611]
    @Test func handshake_justBeforeDeadline_acceptsExactSizeAndIgnoresDuplicate() throws {
        let hello = try fixture("compatible")
        var exchange = EngineExchange(command: start, now: 0)
        let line = hello + Data(repeating: 32, count: 1_048_576 - hello.count)
        let actions = exchange.receive(line, now: 2.999)
        #expect(actions == [.send(2, start)])
        let duplicate = exchange.receive(hello, now: 3)
        #expect(duplicate.isEmpty)
        let started = exchange.receive(try fixture("started"), now: 4)
        #expect(started.isEmpty)
        let down = exchange.control(.down, now: 5)
        #expect(down == [.send(3, .down)])
        let ok = exchange.receive(try fixture("ok"), now: 14.999)
        #expect(ok.isEmpty)
        let expired = exchange.expire(now: 15)
        #expect(expired.isEmpty)
    }

    /// [TC-MAC-604]
    @Test func frames_invalidOrTruncated_failOnce() throws {
        for line in [
            Data([0xff]), Data(repeating: 32, count: 1_048_577),
            Data(#"{"id":1,"reply":{"ok":{}}}"#.utf8),
            Data(#"{"id":1,"reply":{"started":{},"failure":"audio_error"}}"#.utf8),
            Data(#"{"id":1,"reply":{"failure":"private"}}"#.utf8),
            Data(#"{"id":1,"reply":{"failure":"audio_error"},"SessionStopped":{"turns_completed":1}}"#.utf8),
            Data(#"{"id":0,"reply":{"ok":{}}}"#.utf8),
        ] {
            var exchange = EngineExchange(command: start, now: 0)
            let failure = exchange.receive(line, now: 1)
            #expect(failure == [invalid])
            let again = exchange.eof(now: 2)
            #expect(again.isEmpty)
        }
        var exchange = EngineExchange(command: start, now: 0)
        _ = exchange.receive(try fixture("compatible"), now: 1)
        let ended = exchange.eof(now: 1)
        #expect(ended == [invalid])
    }
}

extension EngineExchangeTests {
    /// [TC-MAC-703]
    @Test func personalVoice_missingCapability_neverSends() throws {
        for (_, command) in VoiceFixture.commands {
            var exchange = EngineExchange(command: command, now: 0)
            let actions = try exchange.receive(fixture("compatible"), now: 1)
            #expect(actions == [incompatible])
        }
    }

    /// [TC-MAC-704]
    @Test func personalVoice_preparation_discardsPresses() throws {
        let command = VoiceFixture.commands[0].1
        for control in [EngineCommand.stop, .lock, .down, .up] {
            var exchange = EngineExchange(command: command, now: 0)
            _ = exchange.control(.down, now: 0)
            let hello = Data(#"{"id":1,"reply":{"hello":{"version":1,"capabilities":["session","pipeline:live-prompt","personal_voice"]}}}"#.utf8)
            let sent = exchange.receive(hello, now: 1)
            #expect(sent == [.send(2, command)])
            _ = try exchange.receive(VoiceFixture.line("preparing"), now: 1)
            let started = try exchange.receive(VoiceFixture.line("started"), now: 2)
            #expect(started == [.message(.event(.preparingVoice(stepMs: 160)))])
            let pressed = exchange.control(.down, now: 2)
            #expect(pressed.isEmpty)
            let action = exchange.control(control, now: 2)
            if control == .lock || control == .stop {
                #expect(action == [.send(3, control)])
                let late = exchange.receive(early, now: 3)
                #expect(late.isEmpty)
            } else {
                #expect(action.isEmpty)
                let ready = exchange.receive(early, now: 3)
                #expect(ready == [.message(.event(.sessionReady(targetLang: "en", route: "USB", aecStatus: "active")))])
                let down = exchange.control(.down, now: 4)
                let up = exchange.control(.up, now: 4)
                #expect(down == [.send(3, .down)])
                #expect(up == [.send(4, .up)])
            }
        }
    }

    /// [TC-MAC-705]
    @Test func personalVoice_tasks_matchIDsAndFinishOnce() throws {
        for (name, command) in VoiceFixture.commands where name == "extract" || name == "preview" {
            var exchange = EngineExchange(command: command, now: 0)
            _ = try exchange.receive(VoiceFixture.line("compatible"), now: 1)
            let accepted = try exchange.receive(VoiceFixture.line(name + "_reply", id: 2), now: 2)
            #expect(accepted.isEmpty)
            #expect(exchange.deadline == 37)
            let other = try exchange.receive(VoiceFixture.line(name == "extract" ? "preview_result" : "record_result"), now: 3)
            #expect(other.isEmpty)
            let cancel = EngineCommand.personalVoiceCancel(taskID: name == "extract" ? "record" : "preview")
            let sent = exchange.control(cancel, now: 4)
            #expect(sent == [.send(3, cancel)])
            _ = try exchange.receive(VoiceFixture.line("cancel_reply", id: 3), now: 5)
            let result = try VoiceFixture.line(name == "extract" ? "record_result" : "cancelled_result")
            let actions = exchange.receive(result, now: 6)
            #expect(try actions == [.message(EngineProtocolCodec.decodeLine(result))])
            let late = exchange.receive(result, now: 7)
            #expect(late.isEmpty)
        }
    }

    /// [TC-MAC-706]
    @Test func personalVoice_queries_decodeReplies() throws {
        let replies: [String: EngineIncomingMessage] = [
            "list": .personalVoices([.init(id: VoiceFixture.id, formatVersion: 1, createdAtUnix: 1800000000)]),
            "check": .personalVoiceRuntime(.init(ready: true, errorCode: nil, expectedDir: VoiceFixture.runtime, modelVersion: "v1")),
            "delete": .ok, "cancel": .ok, "busy": .failure(code: "session_active"),
        ]
        for (name, message) in replies {
            let item = try #require(VoiceFixture.commands.first { $0.0 == (name == "busy" ? "delete" : name) })
            var exchange = EngineExchange(command: item.1, now: 0)
            _ = try exchange.receive(VoiceFixture.line("compatible"), now: 1)
            let actions = try exchange.receive(VoiceFixture.line(name == "busy" ? name : name + "_reply", id: 2), now: 2)
            #expect(actions == [.message(message)])
        }
    }
}

extension EngineExchangeTests {
    /// [TC-MAC-711]
    @Test func personalVoice_failedPreparation_ignoresLateReady() throws {
        for terminal in [try VoiceFixture.line("failed"), Data(#"{"SessionStopped":{"turns_completed":0}}"#.utf8)] {
            var exchange = EngineExchange(command: VoiceFixture.commands[0].1, now: 0)
            _ = try exchange.receive(VoiceFixture.line("compatible"), now: 1)
            _ = try exchange.receive(VoiceFixture.line("started"), now: 2)
            let finished = exchange.receive(terminal, now: 3)
            #expect(try finished == [.message(EngineProtocolCodec.decodeLine(terminal))])
            let ready = exchange.receive(early, now: 4)
            let down = exchange.control(.down, now: 5)
            #expect(ready.isEmpty && down.isEmpty)
        }
    }

    /// [TC-MAC-712]
    @Test func personalVoice_acceptedTask_enforcesDeadlineAndIdentity() throws {
        var exchange = EngineExchange(command: VoiceFixture.commands[3].1, now: 0)
        _ = try exchange.receive(VoiceFixture.line("compatible"), now: 1)
        var mismatch = exchange
        let wrong = try mismatch.receive(VoiceFixture.line("preview_reply", id: 2), now: 2)
        #expect(wrong == [invalid])
        _ = try exchange.receive(VoiceFixture.line("extract_reply", id: 2), now: 2)
        let expired = exchange.expire(now: 37)
        let late = try exchange.receive(VoiceFixture.line("record_result"), now: 38)
        #expect(expired == [timeout])
        #expect(late.isEmpty)
    }
}
