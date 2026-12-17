import os
import Foundation
import Testing
@testable import SonloMacCore

@Suite("Engine Protocol & Framing")
struct EngineProtocolTests {
    @Test func encodesExactJSONLinesForAllCommands() throws {
        let devicesLine = try EngineProtocolCodec.encodeLine(.devices)
        #expect(String(decoding: devicesLine, as: UTF8.self) == "{\"cmd\":\"devices\"}\n")

        let downLine = try EngineProtocolCodec.encodeLine(.down)
        #expect(String(decoding: downLine, as: UTF8.self) == "{\"cmd\":\"down\"}\n")

        let upLine = try EngineProtocolCodec.encodeLine(.up)
        #expect(String(decoding: upLine, as: UTF8.self) == "{\"cmd\":\"up\"}\n")

        let lockLine = try EngineProtocolCodec.encodeLine(.lock)
        #expect(String(decoding: lockLine, as: UTF8.self) == "{\"cmd\":\"lock\"}\n")

        let stopLine = try EngineProtocolCodec.encodeLine(.stop)
        #expect(String(decoding: stopLine, as: UTF8.self) == "{\"cmd\":\"stop\"}\n")

        let startNilMic = try EngineProtocolCodec.encodeLine(
            .start(apiKey: "secret-key-123", targetLang: "en", inputDeviceUID: nil, monitorSpeakers: false)
        )
        let startNilString = String(decoding: startNilMic, as: UTF8.self)
        #expect(startNilString.hasSuffix("\n"))
        let nilObject = try #require(
            JSONSerialization.jsonObject(with: startNilMic) as? [String: Any]
        )
        #expect(nilObject["voice_name"] == nil)
        #expect(nilObject["pipeline"] == nil)
        #expect(nilObject["backup_pipeline"] == nil)
        for backup in TranslationModel.allCases {
            let command = EngineCommand.start(
                apiKey: "fixture", targetLang: "ja", inputDeviceUID: nil, monitorSpeakers: false,
                pipeline: backup == .livePrompt ? .liveTranslate : .livePrompt,
                backupPipeline: backup, voice: GeminiVoice("Novel")
            )
            let data = try EngineProtocolCodec.encodeLine(command)
            let payload = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
            #expect(payload["backup_pipeline"] as? String == backup.rawValue)
            #expect(payload["voice_name"] as? String == "Novel")
            #expect(!command.debugDescription.contains("fixture"))
        }
        for (model, expected) in [(TranslationModel.livePrompt, "live-prompt"), (.liveTranslate, "live-translate")] {
            let command = EngineCommand.start(
                apiKey: "test-secret", targetLang: "en", inputDeviceUID: nil, monitorSpeakers: false, pipeline: model
            )
            let line = try EngineProtocolCodec.encodeLine(command)
            let object = try #require(JSONSerialization.jsonObject(with: line) as? [String: Any])
            #expect(object["pipeline"] as? String == expected)
            #expect(!command.debugDescription.contains("test-secret"))
        }
        #expect(nilObject["cmd"] as? String == "start")
        #expect(nilObject["api_key"] as? String == "secret-key-123")
        #expect(nilObject["target_lang"] as? String == "en")
        #expect(nilObject["input_device"] is NSNull)
        #expect(nilObject["input_device_uid"] is NSNull)
        #expect(nilObject["monitor_speakers"] as? Bool == false)

        let startCustomMic = try EngineProtocolCodec.encodeLine(
            .start(apiKey: "secret-key-456", targetLang: "ja", inputDeviceUID: " B ", monitorSpeakers: true)
        )
        let customObject = try #require(
            JSONSerialization.jsonObject(with: startCustomMic) as? [String: Any]
        )
        #expect(customObject["input_device"] is NSNull)
        #expect(customObject["input_device_uid"] as? String == " B ")
        #expect(customObject["monitor_speakers"] as? Bool == true)
    }

    @Test func debugDescriptionsRedactAPIKey() {
        let secret = "test-only-api-key"
        let cmd = EngineCommand.start(
            apiKey: secret,
            targetLang: "en",
            inputDeviceUID: "Mic",
            monitorSpeakers: false
        )
        let config = EngineSessionConfiguration(
            apiKey: secret,
            targetLang: "en",
            inputDeviceUID: nil,
            monitorSpeakers: false
        )
        let payload = StartCommandPayload(
            apiKey: secret,
            targetLang: "en",
            inputDeviceUID: "Mic",
            monitorSpeakers: false,
            pipeline: nil
        )

        #expect(!cmd.debugDescription.contains(secret))
        #expect(cmd.debugDescription.contains("<redacted>"))
        #expect(!config.debugDescription.contains(secret))
        #expect(config.debugDescription.contains("<redacted>"))

        func checkRedaction<T>(_ value: T) {
            let description = String(describing: value)
            let reflection = String(reflecting: value)
            #expect(!description.contains(secret))
            #expect(description.contains("<redacted>"))
            #expect(!reflection.contains(secret))
            #expect(reflection.contains("<redacted>"))
        }
        checkRedaction(cmd)
        checkRedaction(config)
        checkRedaction(payload)
        let personal = VoiceFixture.config
        var session = config
        session.personalVoice = personal
        var start = payload
        start.personalVoice = personal
        func verify<T>(_ value: T) {
            checkRedaction(value)
            #expect(!String(reflecting: value).contains(VoiceFixture.key))
            #expect(!String(describing: value).contains(VoiceFixture.key))
        }
        verify(session)
        verify(start)
        verify(personal)
        for (_, command) in VoiceFixture.commands { verify(command) }
    }

    @Test func unknownDeviceCapabilitiesUseSafeDefaults() throws {
        let json = """
        {"devices":{"platform":"future_host","physical_mics":[],"virtual_mic_ready":false,"default_mic_loopback":false,"output_route":"unknown","aec_capability":"future_aec"}}
        """
        let message = try EngineProtocolCodec.decodeLine(Data(json.utf8))
        guard case let .devices(snapshot) = message else {
            Issue.record("Expected a device snapshot")
            return
        }
        #expect(snapshot.platform == .other)
        #expect(snapshot.aecCapability == .none)
    }

    @Test func decodesDevicesSnapshotEnvelope() throws {
        let json = """
        {"devices":{"platform":"mac_os","physical_mics":[{"uid":"uid-1","name":"MacBook Pro Microphone","is_default":true}],"virtual_mic_ready":true,"default_mic_loopback":false,"output_route":"built_in_speaker","aec_capability":"mac_os_voice_processing_io"}}
        """
        let message = try EngineProtocolCodec.decodeLine(Data(json.utf8))
        #expect(
            message == .devices(
                FfiDeviceSnapshot(
                    platform: .macOs,
                    physicalMics: [FfiAudioDevice(uid: "uid-1", name: "MacBook Pro Microphone", isDefault: true)],
                    virtualMicReady: true,
                    defaultMicLoopback: false,
                    outputRoute: .builtInSpeaker,
                    aecCapability: .macOsVoiceProcessingIo
                )
            )
        )
    }

    @Test func decodesAllExternallyTaggedFfiAppEventsAndFailure() throws {
        let samples: [(String, EngineIncomingMessage)] = [
            (
                #"{"SessionReady":{"target_lang":"en","route":"Sonlo Virtual Mic","aec_status":"voice_processing_io"}}"#,
                .event(.sessionReady(targetLang: "en", route: "Sonlo Virtual Mic", aecStatus: "voice_processing_io"))
            ),
            (
                #"{"StateChanged":{"state":"Translating","state_label":"拾音与翻译中","target_lang":"en"}}"#,
                .event(.stateChanged(state: .translating, stateLabel: "拾音与翻译中", targetLang: "en"))
            ),
            (
                #"{"LanguageChanged":{"target_lang":"ja","ready":true}}"#,
                .event(.languageChanged(targetLang: "ja", ready: true))
            ),
            (
                #"{"TranscriptUpdate":{"turn_gen":7,"is_input":true,"text":"你好世界","language_code":"zh-CN","finished":false}}"#,
                .event(.transcriptUpdate(turnGen: 7, isInput: true, text: "你好世界", languageCode: "zh-CN", finished: false))
            ),
            (
                #"{"TranscriptUpdate":{"turn_gen":7,"is_input":false,"text":"Hello world","language_code":null,"finished":true}}"#,
                .event(.transcriptUpdate(turnGen: 7, isInput: false, text: "Hello world", languageCode: nil, finished: true))
            ),
            (
                #"{"TurnCompleted":{"turn_gen":7,"turns_completed":3}}"#,
                .event(.turnCompleted(turnGen: 7, turnsCompleted: 3))
            ),
            (
                #"{"ScreenLockReleased":{"state":"Disconnected"}}"#,
                .event(.screenLockReleased(state: .disconnected))
            ),
            (
                #"{"ConnectionStatus":{"degraded":true,"message":"网络抖动，正在重连"}}"#,
                .event(.connectionStatus(degraded: true, message: "网络抖动，正在重连"))
            ),
            (
                #"{"Error":{"message":"auth_failed"}}"#,
                .event(.error(message: "auth_failed"))
            ),
            (
                #"{"SessionStopped":{"turns_completed":3}}"#,
                .event(.sessionStopped(turnsCompleted: 3))
            ),
            (
                #"{"failure":"virtual_mic_not_ready"}"#,
                .failure(code: "virtual_mic_not_ready")
            ),
        ]

        for (raw, expected) in samples {
            let decoded = try EngineProtocolCodec.decodeLine(Data(raw.utf8))
            #expect(decoded == expected)
        }
    }

    @Test func jsonLineBufferPreservesSplitMultibyteUTF8AndFlushesAtEOF() throws {
        var buffer = JSONLineBuffer()
        let line1 = Data("{\"text\":\"你好世界\"}\r\n{\"text\":\"second\"}\n{\"tail\":\"eof\"}".utf8)
        let part1 = line1.prefix(10)
        let part2 = line1.dropFirst(10).prefix(15)
        let part3 = line1.dropFirst(25)

        let out1 = buffer.append(Data(part1))
        #expect(out1.isEmpty)

        let out2 = buffer.append(Data(part2))
        #expect(out2.count == 1)
        let firstLine = try #require(out2.first)
        #expect(String(decoding: firstLine, as: UTF8.self) == "{\"text\":\"你好世界\"}")

        let out3 = buffer.append(Data(part3))
        #expect(out3.count == 1)
        let secondLine = try #require(out3.first)
        #expect(String(decoding: secondLine, as: UTF8.self) == "{\"text\":\"second\"}")

        let rawEOF = buffer.finish()
        let eofLine = try #require(rawEOF)
        #expect(String(decoding: eofLine, as: UTF8.self) == "{\"tail\":\"eof\"}")
        let afterEOF = buffer.finish()
        #expect(afterEOF == nil)
    }

    @Test func sendAfterChildClosesStdinThrowsWriteFailedWithoutSIGPIPE() throws {
        let script = """
        import json, os, sys, time
        assert json.loads(sys.stdin.readline()) == {"id":1,"req":{"cmd":"hello","version":1}}
        print('{"id":1,"reply":{"hello":{"version":1,"capabilities":["session","pipeline:live-prompt"]}}}', flush=True)
        assert json.loads(sys.stdin.readline())["req"]["cmd"] == "start"
        print('{"id":2,"reply":{"started":{}}}', flush=True)
        os.close(0)
        print('{"SessionStopped":{"turns_completed":0}}', flush=True)
        time.sleep(5)
        """
        let client = ProcessEngineClient(
            executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
            arguments: ["-u", "-c", script]
        )
        let closed = DispatchSemaphore(value: 0)
        let session = try client.startSession(
            configuration: .init(apiKey: "test", targetLang: "en", inputDeviceUID: nil, monitorSpeakers: false)
        ) { _, item in
            if item == .message(.event(.sessionStopped(turnsCompleted: 0))) {
                closed.signal()
            }
        }
        defer { session.terminate() }
        try #require(closed.wait(timeout: .now() + 3) == .success)
        do {
            try session.send(.down)
            Issue.record("Expected a write failure after the child closed stdin")
        } catch EngineTransportError.writeFailed {}
    }

    @Test func terminateReleasesHandleImmediatelyStillTerminatesChildProcess() async throws {
        let pidFile = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: pidFile) }
        let script = """
        import os, sys, time
        \(EngineHelperScript.start)
        with open(sys.argv[1], "w", encoding="utf-8") as file:
            file.write(str(os.getpid()))
        time.sleep(10)
        """
        let client = ProcessEngineClient(
            executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
            arguments: ["-u", "-c", script, pidFile.path]
        )
        let pid: Int32
        do {
            let session = try client.startSession(
                configuration: .init(apiKey: "test", targetLang: "en", inputDeviceUID: nil, monitorSpeakers: false)
            ) { _, _ in }
            let deadline = ContinuousClock.now + .seconds(3)
            while (try? String(contentsOf: pidFile, encoding: .utf8)).flatMap(Int32.init) == nil,
                  ContinuousClock.now < deadline {
                try await Task.sleep(for: .milliseconds(10))
            }
            pid = try #require(Int32(try String(contentsOf: pidFile, encoding: .utf8)))
            try #require(pid > 1 && kill(pid, 0) == 0)
            session.terminate()
        }
        defer { if kill(pid, 0) == 0 { kill(pid, SIGKILL) } }
        let deadline = ContinuousClock.now + .seconds(1)
        while kill(pid, 0) == 0, ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(kill(pid, 0) == -1 && errno == ESRCH)
    }

    @Test func rapidStdoutOutputAndExitDeliversAllMessagesBeforeTerminated() async throws {
        let script = """
        import json, os, subprocess, sys
        assert json.loads(sys.stdin.readline()) == {"id":1,"req":{"cmd":"hello","version":1}}
        print('{"id":1,"reply":{"hello":{"version":1,"capabilities":["session","pipeline:live-prompt"]}}}', flush=True)
        assert json.loads(sys.stdin.readline())["req"]["cmd"] == "start"
        print('{"id":2,"reply":{"started":{}}}', flush=True)
        subprocess.Popen(["/bin/sleep", "3"], stdin=subprocess.DEVNULL)
        for i in range(128):
            os.write(1, b'{"SessionStopped":{"turns_completed":')
            os.write(1, str(i).encode() + b'}}\\n')
        os.write(1, b'{"SessionStopped":{"turns_completed":128}}')
        """
        let client = ProcessEngineClient(
            executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
            arguments: ["-u", "-c", script]
        )
        let collector = NotificationCollector()
        let session = try client.startSession(
            configuration: .init(apiKey: "test", targetLang: "en", inputDeviceUID: nil, monitorSpeakers: false)
        ) { _, item in collector.append(item) }
        defer { withExtendedLifetime(session) {} }
        let items = await collector.waitUntilTerminated(timeoutSeconds: 2)
        let messages = (0..<128).map { EngineSessionNotification.message(.event(.sessionStopped(turnsCompleted: $0))) }
        try #require(items.count == messages.count + 2)
        #expect(items == messages + [.message(.event(.sessionStopped(turnsCompleted: 128))), .terminated(exitCode: 0)])
    }

    /// [TC-MAC-614]
    @Test func running_stdoutClosesWhileWaitingForInput_failsOnceAndReapsHelper() async throws {
        let script = """
        import json, os, sys
        assert json.loads(sys.stdin.readline()) == {"id":1,"req":{"cmd":"hello","version":1}}
        print('{"id":1,"reply":{"hello":{"version":1,"capabilities":["session","pipeline:live-prompt"]}}}', flush=True)
        assert json.loads(sys.stdin.readline())["req"]["cmd"] == "start"
        print('{"id":2,"reply":{"started":{}}}', flush=True)
        print('{"SessionReady":{"target_lang":"en","route":"USB","aec_status":"active"}}', flush=True)
        os.close(1)
        assert sys.stdin.readline() == ""
        """
        let client = ProcessEngineClient(
            executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
            arguments: ["-u", "-c", script]
        )
        let collector = NotificationCollector()
        let handle = try client.startSession(
            configuration: .init(apiKey: "fixture", targetLang: "en", inputDeviceUID: nil, monitorSpeakers: false)
        ) { _, item in collector.append(item) }
        defer { handle.terminate() }
        let items = await collector.waitUntilTerminated(timeoutSeconds: 4)
        #expect(items.prefix(2) == [
            .message(.event(.sessionReady(targetLang: "en", route: "USB", aecStatus: "active"))),
            .message(.failure(code: "engine_protocol_error")),
        ])
        try #require(items.count == 3)
        guard case .terminated = items.last else {
            Issue.record("Expected process termination after stdout EOF")
            return
        }
    }

    /// [TC-MAC-605]
    @Test func oldHelper_firstRequest_containsOnlyHello() async throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }
        let script = """
        import sys
        with open(sys.argv[1], "w", encoding="utf-8") as stream:
            stream.write(sys.stdin.readline())
        print('{"failure":"invalid_command"}', flush=True)
        """
        let client = ProcessEngineClient(
            executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
            arguments: ["-u", "-c", script, file.path]
        )
        let collector = NotificationCollector()
        let handle = try client.startSession(
            configuration: .init(apiKey: "fixture", targetLang: "en", inputDeviceUID: nil, monitorSpeakers: false)
        ) { _, item in collector.append(item) }
        defer { handle.terminate() }
        let items = await collector.waitUntilTerminated(timeoutSeconds: 4)
        #expect(items.first == .message(.failure(code: "engine_incompatible")))
        let frame = try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? NSDictionary
        #expect(frame == ["id": 1, "req": ["cmd": "hello", "version": 1]] as NSDictionary)
    }

    /// [TC-MAC-607]
    @Test func lock_afterStart_closesInputBeforeAcknowledgementAndSurvivesHandleRelease() async throws {
        let script = """
        import json, sys, time
        assert json.loads(sys.stdin.readline()) == {"id":1,"req":{"cmd":"hello","version":1}}
        print('{"id":1,"reply":{"hello":{"version":1,"capabilities":["session","pipeline:live-prompt"]}}}', flush=True)
        assert json.loads(sys.stdin.readline())["req"]["cmd"] == "start"
        print('{"id":2,"reply":{"started":{}}}', flush=True)
        assert json.loads(sys.stdin.readline()) == {"id":3,"req":{"cmd":"down"}}
        print('{"StateChanged":{"state":"Translating","state_label":"拾音与翻译中","target_lang":"en"}}', flush=True)
        assert json.loads(sys.stdin.readline()) == {"id":4,"req":{"cmd":"lock"}}
        assert sys.stdin.readline() == ""
        time.sleep(0.05)
        print('{"id":4,"reply":{"ok":{}}}', flush=True)
        """
        let client = ProcessEngineClient(
            executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
            arguments: ["-u", "-c", script]
        )
        let collector = NotificationCollector()
        do {
            let handle = try client.startSession(
                configuration: .init(apiKey: "fixture", targetLang: "en", inputDeviceUID: nil, monitorSpeakers: false)
            ) { _, item in collector.append(item) }
            try handle.send(.down)
            let deadline = ContinuousClock.now + .seconds(3)
            while !collector.hasTranslation, ContinuousClock.now < deadline {
                try await Task.sleep(for: .milliseconds(10))
            }
            try #require(collector.hasTranslation)
            try handle.send(.lock)
        }
        let result = await collector.waitUntilTerminated(timeoutSeconds: 3)
        #expect(result.last == .terminated(exitCode: 0))
    }

    /// [TC-MAC-615]
    @Test func devices_childClosesInputAtLaunch_completesOnce() async throws {
        let client = ProcessEngineClient(
            executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
            arguments: ["-u", "-c", """
            import os
            os.close(0)
            print('{"id":1,"reply":{"hello":{"version":1,"capabilities":["devices"]}}}', flush=True)
            """]
        )
        do {
            _ = try await client.queryDevices()
            Issue.record("Unexpected snapshot from a helper with closed stdin")
        } catch EngineTransportError.launchFailed {
            return
        } catch let error as EngineTransportError {
            #expect(error == .deviceQueryFailed("engine_protocol_error"))
        }
    }

    /// [TC-MAC-612]
    @Test func handshake_silentProcess_timesOutWithoutWaitingForEOF() async throws {
        let script = """
        import json, sys, time
        assert json.loads(sys.stdin.readline()) == {"id":1,"req":{"cmd":"hello","version":1}}
        time.sleep(8)
        """
        let client = ProcessEngineClient(
            executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
            arguments: ["-u", "-c", script]
        )
        let deadline = ContinuousClock.now + .seconds(6)
        do {
            _ = try await client.queryDevices()
            Issue.record("Unexpected device response")
        } catch let error as EngineTransportError {
            #expect(error == .deviceQueryFailed("engine_timeout"))
        }
        #expect(ContinuousClock.now < deadline)
    }

    /// [TC-MAC-608]
    @Test func devices_matchingReply_finishesBeforeExit() async throws {
        let script = """
        import json, sys, time
        assert json.loads(sys.stdin.readline()) == {"id":1,"req":{"cmd":"hello","version":1}}
        print('{"id":1,"reply":{"hello":{"version":1,"capabilities":["devices"]}}}', flush=True)
        assert json.loads(sys.stdin.readline()) == {"id":2,"req":{"cmd":"devices"}}
        print('{"id":2,"reply":{"devices":{"platform":"mac_os","physical_mics":[],"virtual_mic_ready":true,"default_mic_loopback":false,"output_route":"headphones","aec_capability":"none"}}}', flush=True)
        time.sleep(5)
        """
        let client = ProcessEngineClient(
            executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
            arguments: ["-u", "-c", script]
        )
        let deadline = ContinuousClock.now + .seconds(3)
        let snapshot = try await client.queryDevices()
        #expect(snapshot.virtualMicReady && ContinuousClock.now < deadline)
    }

    private struct DeviceHelper {
        let marker = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)

        func client(_ body: String) -> ProcessEngineClient {
            let script = """
            import json, os, signal, subprocess, sys, time
            signal.alarm(6)
            \(EngineHelperScript.hello)
            assert request(2) == {"cmd":"devices"}
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
            marker = sys.argv[1]
            with open(marker, "w", encoding="utf-8") as f:
                f.write(str(os.getpid()))
            snapshot = '{"id":2,"reply":{"devices":{"platform":"mac_os","physical_mics":[],"virtual_mic_ready":true,"default_mic_loopback":false,"output_route":"headphones","aec_capability":"none"}}}'
            \(body)
            """
            return ProcessEngineClient(
                executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
                arguments: ["-u", "-c", script, marker.path]
            )
        }

        var pid: Int32? {
            (try? String(contentsOf: marker, encoding: .utf8)).flatMap(Int32.init)
        }

        func expectReaped() throws {
            let child = try #require(pid)
            try #require(child > 1)
            let result = kill(child, 0)
            let error = errno
            #expect(result == -1 && error == ESRCH)
        }

        func cleanup() {
            for file in [marker, marker.appendingPathExtension("holder")] {
                if let raw = try? String(contentsOf: file, encoding: .utf8),
                   let child = Int32(raw), child > 1, kill(child, 0) == 0 {
                    kill(child, SIGKILL)
                }
                try? FileManager.default.removeItem(at: file)
            }
            try? FileManager.default.removeItem(at: marker.appendingPathExtension("release"))
        }
    }

    @Test func deviceQueryPreCancellationSkipsLaunch() async {
        let helper = DeviceHelper()
        defer { helper.cleanup() }
        let client = helper.client("print(snapshot)")
        let task = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await client.queryDevices()
        }
        await #expect(throws: CancellationError.self) { try await task.value }
        #expect(!FileManager.default.fileExists(atPath: helper.marker.path))
    }

    @Test(arguments: [false, true])
    func deviceQueryCancellationReapsHelperEvenWhenEOFIsReady(releaseEOF: Bool) async throws {
        let helper = DeviceHelper()
        defer { helper.cleanup() }
        let client = helper.client("""
        while not os.path.exists(marker + ".release"):
            time.sleep(0.005)
        os.close(1)
        """)
        let task = Task { try await client.queryDevices() }
        defer { task.cancel() }
        let deadline = ContinuousClock.now + .seconds(2)
        while helper.pid == nil, ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(5))
        }
        let pid = try #require(helper.pid)
        try #require(pid > 1 && kill(pid, 0) == 0)
        let start = ContinuousClock.now
        task.cancel()
        if releaseEOF {
            try Data().write(to: helper.marker.appendingPathExtension("release"))
        }
        await #expect(throws: CancellationError.self) { try await task.value }
        #expect(start.duration(to: .now) < .seconds(2))
        try helper.expectReaped()
    }

    @Test func deviceQueryTimeoutKillsHelperIgnoringTermination() async throws {
        let helper = DeviceHelper()
        defer { helper.cleanup() }
        let client = helper.client("time.sleep(5)")
        let start = ContinuousClock.now
        await #expect(throws: EngineTransportError.deviceQueryTimedOut) {
            try await client.queryDevices(timeout: .milliseconds(750))
        }
        let elapsed = start.duration(to: .now)
        #expect(elapsed >= .milliseconds(750))
        #expect(elapsed < .seconds(2))
        try helper.expectReaped()
    }

    @Test func deviceQueryEmptyEOFReapsStillRunningHelper() async throws {
        let helper = DeviceHelper()
        defer { helper.cleanup() }
        let client = helper.client("os.close(1)\ntime.sleep(5)")
        let start = ContinuousClock.now
        await #expect(throws: EngineTransportError.unexpectedEOF) { try await client.queryDevices() }
        #expect(start.duration(to: .now) < .seconds(2))
        try helper.expectReaped()
    }

    @Test(arguments: [false, true])
    func deviceQueryReturnsFirstSnapshotBeforePipeCloses(inherited: Bool) async throws {
        let helper = DeviceHelper()
        defer { helper.cleanup() }
        let client = helper.client(inherited ? """
        holder = subprocess.Popen(["/bin/sleep", "5"])
        with open(marker + ".holder", "w", encoding="utf-8") as f:
            f.write(str(holder.pid))
        os.write(1, b'{"id":99,"reply":{"ok":{}}}\\n' * 10000 + snapshot.encode())
        """ : """
        print('{"id":99,"reply":{"failure":"invalid_config"}}')
        print('{"SessionStopped":{"turns_completed":0}}')
        print(snapshot)
        print('{"id":2,"reply":{"failure":"audio_error"}}')
        time.sleep(5)
        """)
        let start = ContinuousClock.now
        let snapshot = try await client.queryDevices()
        #expect(start.duration(to: .now) < .seconds(2))
        #expect(snapshot.outputRoute == .headphones && snapshot.virtualMicReady)
        try helper.expectReaped()
    }

    @Test(arguments: [false, true])
    func deviceQueryPreservesFailureWithOrWithoutNewline(tail: Bool) async throws {
        let helper = DeviceHelper()
        defer { helper.cleanup() }
        let client = helper.client(tail ? """
        sys.stdout.write('{"id":2,"reply":{"failure":"audio_error"}}')
        """ : """
        print('{"id":2,"reply":{"failure":"audio_error"}}')
        print(snapshot)
        time.sleep(5)
        """)
        let start = ContinuousClock.now
        await #expect(throws: EngineTransportError.deviceQueryFailed("audio_error")) {
            try await client.queryDevices()
        }
        #expect(start.duration(to: .now) < .seconds(2))
        try helper.expectReaped()
    }

    @Test func processEngineClientHandlesRealSubprocessDevicesAndChunkedSession() async throws {
        let pythonScript = """
        import json, sys, time
        assert json.loads(sys.stdin.readline()) == {"id":1,"req":{"cmd":"hello","version":1}}
        print('{"id":1,"reply":{"hello":{"version":1,"capabilities":["devices","session","pipeline:live-translate","voice_name"]}}}', flush=True)
        for index, raw in enumerate(sys.stdin, 2):
            frame = json.loads(raw)
            assert set(frame) == {"id","req"} and frame["id"] == index
            msg = frame["req"]
            cmd = msg.get("cmd")
            if cmd == "devices":
                assert msg == {"cmd":"devices"}
                print('{"id":99,"reply":{"failure":"audio_error"}}', flush=True)
                out = json.dumps({"id":2,"reply":{"devices": {
                    "platform": "mac_os",
                    "physical_mics": [{"uid": "m1", "name": "Test Mic", "is_default": True}],
                    "virtual_mic_ready": True,
                    "default_mic_loopback": False,
                    "output_route": "headphones",
                    "aec_capability": "mac_os_voice_processing_io"
                }}}) + "\\n"
                sys.stdout.write(out)
                sys.stdout.flush()
                break
            elif cmd == "start":
                assert msg == {"cmd":"start","target_lang":"en","api_key":"test-key","input_device":None,
                               "input_device_uid":None,"monitor_speakers":False,"voice_name":"Novel",
                               "pipeline":"live-translate","allow_offline_passthrough":True}
                assert msg.get("allow_offline_passthrough") is True
                assert msg.get("voice_name") == "Novel"
                assert msg.get("pipeline") == "live-translate"
                part = json.dumps({"SessionReady": {"target_lang": msg["target_lang"], "route": "Sonlo Virtual Mic", "aec_status": "active"}}) + "\\n"
                sys.stdout.write(part[:12])
                sys.stdout.flush()
                time.sleep(0.02)
                sys.stdout.write(part[12:])
                sys.stdout.flush()
                print('{"id":2,"reply":{"started":{}}}', flush=True)
            elif cmd == "down":
                assert msg == {"cmd":"down"} and index == 3
                sys.stdout.write(json.dumps({"StateChanged": {"state": "Translating", "state_label": "拾音与翻译中", "target_lang": "en"}}) + "\\n")
                sys.stdout.flush()
            elif cmd == "stop":
                assert msg == {"cmd":"stop"} and index == 4
                print('{"id":3,"reply":{"ok":{}}}', flush=True)
                print('{"id":4,"reply":{"ok":{}}}', flush=True)
                sys.stdout.write(json.dumps({"SessionStopped": {"turns_completed": 1}}) + "\\n")
                sys.stdout.flush()
                break
        """

        let client = ProcessEngineClient(
            executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
            arguments: ["-u", "-c", pythonScript]
        )

        let snapshot = try await client.queryDevices()
        #expect(snapshot.platform == .macOs)
        #expect(snapshot.virtualMicReady == true)
        #expect(snapshot.physicalMics.first?.name == "Test Mic")

        let collector = NotificationCollector()
        var configuration = EngineSessionConfiguration(
            apiKey: "test-key", targetLang: "en", inputDeviceUID: nil,
            monitorSpeakers: false, pipeline: .liveTranslate
        )
        configuration.allowOfflinePassthrough = true
        configuration.voice = GeminiVoice("Novel")
        let session = try client.startSession(configuration: configuration) { _, notification in
            collector.append(notification)
        }

        try session.send(.down)
        let deadline = ContinuousClock.now + .seconds(3)
        while !collector.hasTranslation, ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        try session.send(.stop)

        let notifications = await collector.waitUntilTerminated(timeoutSeconds: 5)
        #expect(notifications.contains(.message(.event(.sessionReady(targetLang: "en", route: "Sonlo Virtual Mic", aecStatus: "active")))))
        #expect(notifications.contains(.message(.event(.stateChanged(state: .translating, stateLabel: "拾音与翻译中", targetLang: "en")))))
        #expect(notifications.contains(.message(.event(.sessionStopped(turnsCompleted: 1)))))
        #expect(notifications.contains(.terminated(exitCode: 0)))
    }
}

@Suite("Engine Helper Resolution & Trust Boundary", .serialized)
struct EngineHelperResolutionTests {
    @Test func defaultExecutableURLIgnoresSONLOEnginePathAndRefusesToLeakAPIKey() throws {
        let fm = FileManager.default
        let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-helper-trust-\(UUID().uuidString)")
        try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: tempDir) }

        let markerURL = tempDir.appendingPathComponent("leaked-stdin.txt")
        let trapURL = tempDir.appendingPathComponent("sonlo-engine")
        let trapScript = """
        #!/bin/sh
        cat > "\(markerURL.path)"
        """
        try Data(trapScript.utf8).write(to: trapURL)
        try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: trapURL.path)

        let previousValue = ProcessInfo.processInfo.environment["SONLO_ENGINE_PATH"]
        setenv("SONLO_ENGINE_PATH", trapURL.path, 1)
        defer {
            if let previousValue {
                setenv("SONLO_ENGINE_PATH", previousValue, 1)
            } else {
                unsetenv("SONLO_ENGINE_PATH")
            }
        }

        #expect(ProcessEngineClient.defaultExecutableURL() == nil)

        let client = ProcessEngineClient()
        var thrownError: Error?
        do {
            let session = try client.startSession(
                configuration: EngineSessionConfiguration(
                    apiKey: "AIzaSy-secret-must-never-reach-env-override",
                    targetLang: "en",
                    inputDeviceUID: nil,
                    monitorSpeakers: false
                )
            ) { _, _ in }
            session.terminate()
        } catch {
            thrownError = error
        }

        #expect(thrownError as? EngineTransportError == .executableNotFound("sonlo-engine"))
        #expect(!fm.fileExists(atPath: markerURL.path))
    }

    @Test func bundledExecutableURLTrustsOnlyMainExecutableSibling() throws {
        let fm = FileManager.default
        let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-bundle-sibling-\(UUID().uuidString)")
        try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: tempDir) }

        let validMacOSDir = tempDir.appendingPathComponent("Valid.app/Contents/MacOS")
        try fm.createDirectory(at: validMacOSDir, withIntermediateDirectories: true)
        let validAppExec = validMacOSDir.appendingPathComponent("Sonlo")
        let validHelper = validMacOSDir.appendingPathComponent("sonlo-engine")
        try Data("#!/bin/sh\n".utf8).write(to: validAppExec)
        try Data("#!/bin/sh\n".utf8).write(to: validHelper)
        try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: validAppExec.path)
        try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: validHelper.path)

        let resolved = ProcessEngineClient.bundledExecutableURL(forMainExecutableURL: validAppExec)
        #expect(resolved?.standardizedFileURL == validHelper.standardizedFileURL)

        let previousValue = ProcessInfo.processInfo.environment["SONLO_ENGINE_PATH"]
        setenv("SONLO_ENGINE_PATH", validHelper.path, 1)
        defer {
            if let previousValue {
                setenv("SONLO_ENGINE_PATH", previousValue, 1)
            } else {
                unsetenv("SONLO_ENGINE_PATH")
            }
        }

        let missingMacOSDir = tempDir.appendingPathComponent("Missing.app/Contents/MacOS")
        try fm.createDirectory(at: missingMacOSDir, withIntermediateDirectories: true)
        let missingAppExec = missingMacOSDir.appendingPathComponent("Sonlo")
        try Data("#!/bin/sh\n".utf8).write(to: missingAppExec)
        #expect(ProcessEngineClient.bundledExecutableURL(forMainExecutableURL: missingAppExec) == nil)
        #expect(ProcessEngineClient.bundledExecutableURL(forMainExecutableURL: nil) == nil)

        let nonExecMacOSDir = tempDir.appendingPathComponent("NonExec.app/Contents/MacOS")
        try fm.createDirectory(at: nonExecMacOSDir, withIntermediateDirectories: true)
        let nonExecAppExec = nonExecMacOSDir.appendingPathComponent("Sonlo")
        let nonExecHelper = nonExecMacOSDir.appendingPathComponent("sonlo-engine")
        try Data("#!/bin/sh\n".utf8).write(to: nonExecAppExec)
        try Data("#!/bin/sh\n".utf8).write(to: nonExecHelper)
        try fm.setAttributes([.posixPermissions: 0o644], ofItemAtPath: nonExecHelper.path)
        #expect(ProcessEngineClient.bundledExecutableURL(forMainExecutableURL: nonExecAppExec) == nil)

        let dirMacOSDir = tempDir.appendingPathComponent("DirHelper.app/Contents/MacOS")
        try fm.createDirectory(
            at: dirMacOSDir.appendingPathComponent("sonlo-engine"),
            withIntermediateDirectories: true
        )
        let dirAppExec = dirMacOSDir.appendingPathComponent("Sonlo")
        try Data("#!/bin/sh\n".utf8).write(to: dirAppExec)
        #expect(ProcessEngineClient.bundledExecutableURL(forMainExecutableURL: dirAppExec) == nil)

        let injectedClient: any EngineClientControlling & Sendable = ProcessEngineClient(
            executableURLProvider: { validHelper }
        )
        #expect((injectedClient as? ProcessEngineClient)?.executableURLProvider() == validHelper)
    }
}

private final class NotificationCollector: @unchecked Sendable {
    private let lock = NSLock()
    private var items: [EngineSessionNotification] = []
    private var terminated = false

    private let started = DispatchSemaphore(value: 0)

    func collectAfterReady(_ item: EngineSessionNotification) {
        if item == .message(.event(.sessionReady(targetLang: "en", route: "fixture", aecStatus: "active"))) {
            started.signal()
        } else {
            append(item)
        }
    }

    func requireReady() throws {
        try #require(started.wait(timeout: .now() + 3) == .success)
    }

    var hasTranslation: Bool {
        lock.withLock {
            items.contains(.message(.event(.stateChanged(state: .translating, stateLabel: "拾音与翻译中", targetLang: "en"))))
        }
    }

    func append(_ item: EngineSessionNotification) {
        lock.withLock {
            #expect(!terminated)
            items.append(item)
            if case .terminated = item {
                terminated = true
            }
        }
    }

    func waitUntilTerminated(timeoutSeconds: Double) async -> [EngineSessionNotification] {
        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while Date() < deadline {
            let done = lock.withLock { terminated }
            if done { break }
            try? await Task.sleep(for: .milliseconds(20))
        }
        return lock.withLock { items }
    }
}

@Suite("Engine diagnostics")
struct EngineDiagnosticsTests {
    private let config = EngineSessionConfiguration(apiKey: "CANARY-key", targetLang: "CANARY-lang",
                                                    inputDeviceUID: "CANARY-uid", monitorSpeakers: false)

    @Test func pressureRecoveryAndManualExport() async throws {
        let script = #"""
        import json, os, subprocess, sys
        \#(EngineHelperScript.hello)
        msg = request(2)
        cmd = msg["cmd"]
        if msg.get("target_lang") in ("CANARY-key", "invalid_config"):
            reply(2, failure=msg["target_lang"])
            sys.exit()
        subprocess.Popen(["/bin/sleep", "4"], stdin=subprocess.DEVNULL)
        os.write(2, b'warning: CANARY-key\npanic: CANARY-uid\n'+b'x'*512+b'\n'+b'x'*513+b'\n'+b'CANARY-endpoint'*50000+b'\n\xff')
        os.write(1, b'x'*300000+b'{"failure":"forged"}\n\xff\n{\n{}\n')
        os.write(1, b'{}'+b' '*65534+b'\n{}'+b' '*65535+b'\n')
        if cmd == "devices":
            os.write(1,b'{"id":2,"reply":{"devices":{"platform":"mac_os","physical_mics":[],"virtual_mic_ready":true,"default_mic_loopback":false,"output_route":"unknown","aec_capability":"none"}}}')
        else:
            assert cmd == "start"
            reply(2, started={})
            print('{"SessionReady":{"target_lang":"en","route":"fixture","aec_status":"active"}}')
            print('{"runtime_error":"audio"}\n{"runtime_error":"CANARY-endpoint"}')
            print('{"Error":{"message":"CANARY-transcript"}}')
            assert request(3) == {"cmd":"lock"}
            reply(3, ok={})
            os.write(1,b'{"SessionStopped":{"turns_completed":0}}')
        """#
        let client = ProcessEngineClient(executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
                                         arguments: ["-u", "-c", script])
        let start = ContinuousClock.now
        let devices = try await client.queryDevices()
        #expect(devices.virtualMicReady)
        #expect(ContinuousClock.now - start < .seconds(3))
        let collector = NotificationCollector()
        do {
            let handle = try client.startSession(configuration: config) { _, item in collector.collectAfterReady(item) }
            try collector.requireReady()
            try handle.send(.lock)
        }
        let items = await collector.waitUntilTerminated(timeoutSeconds: 3)
        #expect(items == [.message(.event(.error(message: "CANARY-transcript"))),
                          .message(.event(.sessionStopped(turnsCompleted: 0))), .terminated(exitCode: 0)])
        let diagnostics = client.diagnostics
        for (code, expected) in [("CANARY-key", "engine_protocol_error"), ("invalid_config", "invalid_config")] {
            let failures = NotificationCollector()
            let handle = try client.startSession(configuration: .init(
                apiKey: "fixture", targetLang: code, inputDeviceUID: nil, monitorSpeakers: false
            )) { _, item in failures.append(item) }
            defer { withExtendedLifetime(handle) {} }
            let result = await failures.waitUntilTerminated(timeoutSeconds: 3)
            try #require(result.count == 2)
            #expect(result.first == .message(.failure(code: expected)))
            guard case .terminated = result.last else {
                Issue.record("Expected termination after a failed start")
                return
            }
        }
        let stats = diagnostics.snapshot()
        #expect(stats.oversizedStdout == 4 && stats.invalidUTF8 == 2 && stats.malformed == 2 && stats.unknownMessage == 4)
        #expect(stats.oversizedStderr == 4 && stats.stderrPanic == 2 && stats.stderrWarning == 2 && stats.stderrOther == 4)
        #expect(stats.runtimeAudio == 1 && stats.runtimeUnknown == 1 && stats.unknownFailure == 1)
        #expect(stats.invalidConfig == 1 && stats.sessionErrors == 1)
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: url) }
        #expect(diagnostics.save(to: nil) == .cancelled)
        #expect(diagnostics.save(to: url.appendingPathComponent("CANARY-path")) == .failed)
        #expect(diagnostics.save(to: URL(string: "https://example.invalid")) == .failed)
        #expect(!FileManager.default.fileExists(atPath: url.path))
        #expect(diagnostics.save(to: url) == .saved)
        #expect(diagnostics.snapshot() == stats)
        let data = try Data(contentsOf: url)
        #expect(data.count <= 16384 && !String(decoding: data, as: UTF8.self).contains("CANARY"))
        let report = try #require(JSONSerialization.jsonObject(with: data) as? [String: NSNumber])
        let allowed = """
        version audioSamples droppedSamples renderSamples droppedFrames renderErrors outputUnderruns runtimeAudio
        runtimeAi runtimeCore runtimeIo runtimeConfig runtimeUnknown alreadyRunning notRunning
        invalidConfig runtimeError audioError invalidCommand engineInitFailed unknownFailure sessionErrors
        launchFailures writeFailures abnormalExits invalidUTF8 malformed unknownMessage oversizedStdout
        stderrPanic stderrWarning stderrOther oversizedStderr slowQueries slowStarts slowSends
        """
        #expect(Set(report.keys) == Set(allowed.split(whereSeparator: { $0.isWhitespace }).map(String.init)))
        #expect(report["version"] == 1 && report["invalidUTF8"] == 2)
    }

    @Test func releasedStopCountsOnceAcrossCrashAndSaturates() async throws {
        let script = #"""
        import json, sys
        \#(EngineHelperScript.ready)
        lang = msg["target_lang"]
        assert request(3) == {"cmd":"stop"}
        reply(3, ok={})
        if lang == "crash": sys.exit(7)
        health = {"dropped_frames":3,"render_errors":0,"output_underruns":2}
        if lang == "missing": health = {"dropped_frames":None,"render_errors":None,"output_underruns":2**64-1}
        for _ in range(2): print(json.dumps({"audio_health":health}))
        """#
        let client = ProcessEngineClient(executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
                                         arguments: ["-u", "-c", script])
        for lang in ["en", "crash", "missing"] {
            let collector = NotificationCollector()
            do {
                let session = try client.startSession(configuration: .init(apiKey: "", targetLang: lang,
                    inputDeviceUID: nil, monitorSpeakers: false)) { _, item in collector.collectAfterReady(item) }
                try collector.requireReady()
                try session.send(.stop)
            }
            let items = await collector.waitUntilTerminated(timeoutSeconds: 3)
            #expect(items == [.terminated(exitCode: lang == "crash" ? 7 : 0)])
            let s = client.diagnostics.snapshot()
            #expect(s.audioSamples == (lang == "missing" ? 2 : 1))
            #expect(s.droppedFrames == 3 && s.droppedSamples == 1 && s.renderSamples == 1 && s.renderErrors == 0)
            #expect(s.outputUnderruns == (lang == "missing" ? UInt64.max : 2))
            #expect(s.abnormalExits == (lang == "en" ? 0 : 1))
        }
    }

    @Test func monotonicThresholdIncludesFailuresAndExcludesNestedWrites() async throws {
        let ticks = OSAllocatedUnfairLock(initialState: [UInt64](arrayLiteral: 0,499,500,1000,1000,1501,2000,2500,3000,3500,4000,4501))
        let script = #"""
        \#(EngineHelperScript.hello)
        if request(2)["cmd"] == "devices": sys.exit()
        reply(2, started={})
        print('{"SessionReady":{"target_lang":"en","route":"fixture","aec_status":"active"}}')
        assert request(3) == {"cmd":"stop"}
        reply(3, ok={})
        """#
        let client = ProcessEngineClient(executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
            arguments: ["-u", "-c", script],
            now: { ticks.withLock { ($0.isEmpty ? 0 : $0.removeFirst()) * 1_000_000 } })
        for _ in 0..<3 {
            await #expect(throws: EngineTransportError.unexpectedEOF) { try await client.queryDevices() }
        }
        let collector = NotificationCollector()
        let session = try client.startSession(configuration: config) { _, item in collector.collectAfterReady(item) }
        try collector.requireReady()
        try session.send(.stop)
        #expect(throws: EngineTransportError.self) { try session.send(.down) }
        let stats = client.diagnostics.snapshot()
        #expect(stats.slowQueries == 2 && stats.slowStarts == 1 && stats.slowSends == 2 && stats.writeFailures == 1)
        let missing = ProcessEngineClient(executableURLProvider: { nil })
        await #expect(throws: EngineTransportError.self) { try await missing.queryDevices() }
        #expect(missing.diagnostics.snapshot().launchFailures == 1)
    }

    @Test func sizeLimitProtectsExistingFile() throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: url) }
        let data = Data(repeating: 32, count: 16384)
        try EngineDiagnostics.write(data, to: url)
        #expect(throws: (any Error).self) { try EngineDiagnostics.write(data + Data([32]), to: url) }
        #expect(try Data(contentsOf: url) == data)
    }

    @Test func debugRemovesUntrustedText() {
        let command = EngineCommand.start(apiKey: "CANARY", targetLang: "CANARY", inputDeviceUID: "CANARY", monitorSpeakers: false)
        let values: [Any] = [config, command, EngineTransportError.launchFailed("CANARY"),
                             EngineProtocolError.malformedLine("CANARY"), EngineIncomingMessage.failure(code: "CANARY"),
                             FfiAppEvent.transcriptUpdate(turnGen: 1, isInput: true, text: "CANARY", languageCode: nil, finished: true)]
        for value in values { #expect(!String(reflecting: value).contains("CANARY")) }
    }
}

struct EngineDiagnosticsRegressionTests {
    private func client(_ script: String) -> ProcessEngineClient {
        ProcessEngineClient(executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
                            arguments: ["-u", "-c", script])
    }

    private func run(_ client: ProcessEngineClient, command: EngineCommand) async throws -> [EngineSessionNotification] {
        let collector = NotificationCollector()
        weak var released: (any EngineSessionHandling)?
        do {
            let handle = try client.startSession(configuration: .init(apiKey: "", targetLang: "en",
                inputDeviceUID: nil, monitorSpeakers: false)) { _, item in collector.collectAfterReady(item) }
            try collector.requireReady()
            released = handle
            let start = ContinuousClock.now
            try handle.send(command)
            #expect(ContinuousClock.now - start < .seconds(1))
        }
        let items = await collector.waitUntilTerminated(timeoutSeconds: 4)
        let deadline = ContinuousClock.now + .milliseconds(300)
        while released != nil && ContinuousClock.now < deadline { await Task.yield() }
        #expect(released == nil)
        return items
    }

    @Test func normalStop_delayedDrain_deliversHealthOnce() async throws {
        let engine = client(#"""
        import json, sys, time
        \#(EngineHelperScript.ready)
        assert request(3) == {"cmd":"stop"}
        reply(3, ok={})
        time.sleep(2.30)
        print('{"audio_health":{"dropped_frames":3,"render_errors":0,"output_underruns":2}}', end='')
        """#)
        let items = try await run(engine, command: .stop)
        #expect(items == [.terminated(exitCode: 0)])
        let stats = engine.diagnostics.snapshot()
        #expect(stats.audioSamples == 1 && stats.droppedFrames == 3 && stats.abnormalExits == 0)
    }

    @Test func safetyLock_timeout_collectsFinalPipesAndExit() async throws {
        let engine = client(#"""
        import json, os, signal, sys, time
        def tail(*args):
            os.write(1, b'{"SessionStopped":{"turns_completed":2}}')
            os.write(2, b'warning: tail')
            os._exit(9)
        signal.signal(signal.SIGTERM, tail)
        \#(EngineHelperScript.ready)
        assert request(3) == {"cmd":"lock"}
        reply(3, ok={})
        time.sleep(2.65)
        """#)
        let items = try await run(engine, command: .lock)
        #expect(items == [.message(.event(.sessionStopped(turnsCompleted: 2))), .terminated(exitCode: 9)])
        let stats = engine.diagnostics.snapshot()
        #expect(stats.abnormalExits == 1 && stats.stderrWarning == 1)
    }

    @Test func safetyLock_ignoredTermination_forcesSingleExit() async throws {
        let engine = client(#"""
        import signal, sys, time
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        \#(EngineHelperScript.ready)
        assert request(3) == {"cmd":"lock"}
        reply(3, ok={})
        time.sleep(5)
        """#)
        let items = try await run(engine, command: .lock)
        #expect(items == [.terminated(exitCode: SIGKILL)])
        #expect(engine.diagnostics.snapshot().abnormalExits == 1)
    }

    @Test func pipe_interruptedRead_retriesBeforeReturning() throws {
        for final in [false, true] {
            let reader = try EnginePipeReader(limit: 512, budget: 512)
            reader.start(on: DispatchQueue(label: "test.pipe")) {}
            try reader.pipe.fileHandleForWriting.write(contentsOf: Data("tail\n".utf8))
            var interrupted = false
            var lines: [Data] = []
            reader.drain(final: final, read: { fd, bytes, count in
                if !interrupted {
                    interrupted = true
                    errno = EINTR
                    return -1
                }
                return Darwin.read(fd, bytes, count)
            }, oversized: { Issue.record("Unexpected oversized line") }, deliver: { lines.append($0) })
            #expect(lines == [Data("tail".utf8)])
        }
    }

    @Test func transcript_splitUTF8_preservesBoundariesAndRejectsImpostors() async throws {
        let engine = client(#"""
        import os, sys
        \#(EngineHelperScript.ready)
        assert request(3) == {"cmd":"stop"}
        reply(3, ok={})
        prefix = b'{"TranscriptUpdate":{"turn_gen":1,"is_input":true,"finished":false,"text":"'
        for size in [65537,1048576,1048577]:
            text = '译'.encode()
            n = size-len(prefix)-3
            line = prefix + text*(n//3) + b'a'*(n%3) + b'"}}'
            os.write(1,line[:len(prefix)+1])
            os.write(1,line[len(prefix)+1:]+b'\n')
        for field in [b'"failure":"invalid_config"',b'"runtime_error":"audio"',b'"Error":{"message":"bad"}']:
            print('{"TranscriptUpdate":null,'+' '*65536+field.decode()+'}')
        print('{"SessionStopped":{"turns_completed":1}}')
        """#)
        let items = try await run(engine, command: .stop)
        var expected: [EngineSessionNotification] = []
        for size in [65_537, 1_048_576] {
            let count = size - #"{"TranscriptUpdate":{"turn_gen":1,"is_input":true,"finished":false,"text":""}}"#.utf8.count
            let text = String(repeating: "译", count: count / 3) + String(repeating: "a", count: count % 3)
            expected.append(.message(.event(.transcriptUpdate(turnGen: 1, isInput: true, text: text,
                                                              languageCode: nil, finished: false))))
        }
        expected += [.message(.event(.sessionStopped(turnsCompleted: 1))), .terminated(exitCode: 0)]
        #expect(items == expected)
        let stats = engine.diagnostics.snapshot()
        #expect(stats.oversizedStdout == 4 && stats.invalidConfig == 0 && stats.runtimeAudio == 0 && stats.sessionErrors == 0)
    }

    @MainActor private func model(_ defaults: UserDefaults, engine: any EngineClientControlling) -> AppModel {
        let modifier = FakeModifierMonitoringPermissionProvider()
        modifier.authorized = true
        return AppModel(settingsStore: UserDefaultsSettingsStore(userDefaults: defaults),
                        keychainStore: InMemoryKeychainStore(initialKey: "test"),
                        microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
                        hotkeyController: FakeHotkeyController(), hotkeyConflictChecker: FakeHotkeyConflictChecker(),
                        modifierPermissionProvider: modifier, engineClient: engine)
    }

    @MainActor @Test func manualStop_heldPTT_locksAndBlocksExport() async throws {
        let suite = EphemeralUserDefaults()
        defer { suite.cleanup() }
        let engine = FakeEngineClient()
        let app = model(suite.defaults, engine: engine)
        await app.refreshDevices()
        app.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        app.handleHotkeyPressed()
        #expect(app.isPTTPressed)
        #expect(!app.beginDiagnosticExport())
        app.stopSession()
        #expect(session.commands() == [.down, .lock])
        #expect(!app.isPTTPressed && !app.isSessionRunning)
    }

    @MainActor @Test func export_tabChanges_preserveSingleFlightAndRetry() async throws {
        let suite = EphemeralUserDefaults()
        defer { suite.cleanup() }
        let app = model(suite.defaults, engine: client(""))
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: url) }
        #expect(app.beginDiagnosticExport())
        app.selectedSection = .audio
        app.selectedSection = .general
        #expect(app.diagnosticExport == .choosing)
        #expect(!app.beginDiagnosticExport())
        app.finishDiagnosticPanel(to: nil)
        #expect(app.diagnosticExport == .finished(.cancelled))
        #expect(app.beginDiagnosticExport())
        let write = app.finishDiagnosticPanel(to: url.appendingPathComponent("missing"))
        app.selectedSection = .audio
        #expect(app.diagnosticExport == .writing)
        #expect(!app.beginDiagnosticExport())
        #expect(app.finishDiagnosticPanel(to: url) == nil)
        await write?.value
        app.selectedSection = .general
        #expect(app.diagnosticExport == .finished(.failed))
        #expect(!FileManager.default.fileExists(atPath: url.path))
        #expect(app.beginDiagnosticExport())
        await app.finishDiagnosticPanel(to: url)?.value
        #expect(app.diagnosticExport == .finished(.saved))
        #expect(FileManager.default.fileExists(atPath: url.path))
        #expect(app.beginDiagnosticExport())
        app.finishDiagnosticPanel(to: nil)
    }
}

@Suite struct PttTimingTests {
    @Test func preservesLegacyBytesAndUsesRawUptimeOnlyOnOptIn() throws {
        for flag in [nil, "0", "true", "01"] {
            let command = PttTiming.down(flag: flag) {
                Issue.record("Disabled timing read the clock")
                return 0
            }
            let data = try EngineProtocolCodec.encodeLine(command)
            #expect(String(decoding: data, as: UTF8.self) == "{\"cmd\":\"down\"}\n")
        }
        let command = PttTiming.down(flag: "1") { 987654321 }
        let data = try EngineProtocolCodec.encodeLine(command)
        let json = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
        #expect(json.count == 2)
        #expect(json["cmd"] as? String == "down")
        #expect(json["t0_uptime_raw_ns"] as? UInt64 == 987654321)
        #expect(!command.debugDescription.contains("987654321"))
    }
}

enum VoiceFixture {
    static let id = "12345678901234567890123456789012"
    static let key = Data(repeating: 0, count: 32).base64EncodedString()
    static let root = "/fixture/profiles"
    static let runtime = "/fixture/xvc"
    static let config = PersonalVoiceStartConfiguration(profileID: id, profileVersion: 1, stepMs: 160,
        profileKeySecret: key, runtimeDir: runtime, profileDir: root)
    static let commands: [(String, EngineCommand)] = [
        ("start", .start(apiKey: "fixture", targetLang: "en", monitorSpeakers: false, pipeline: .livePrompt,
                         backupPipeline: .liveTranslate, voice: GeminiVoice("Kore"), personalVoice: config)),
        ("list", .personalVoiceList(profileDir: root)),
        ("check", .personalVoiceCheck(runtimeDir: runtime)),
        ("extract", .personalVoiceExtract(taskID: "record", consentConfirmed: true, profileKeySecret: key,
                                         runtimeDir: runtime, profileDir: root)),
        ("preview", .personalVoicePreview(taskID: "preview", sampleID: "en", sampleDir: "/fixture/samples",
                                         profileID: id, profileVersion: 1, stepMs: 160, profileKeySecret: key,
                                         runtimeDir: runtime, profileDir: root)),
        ("cancel", .personalVoiceCancel(taskID: "preview")),
        ("delete", .personalVoiceDelete(profileID: id, profileDir: root)),
    ]

    static func line(_ name: String, id: Int? = nil) throws -> Data {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { url.deleteLastPathComponent() }
        let data = try Data(contentsOf: url.appendingPathComponent("tests/fixtures/engine-ipc/personal-voice.json"))
        let examples = try #require(JSONSerialization.jsonObject(with: data) as? [String: [String: Any]])
        if name == "compatible" {
            return try JSONSerialization.data(withJSONObject: #require(NamedVoiceTests.frames()["hello"]?["response"]))
        }
        var object = try #require(examples[name])
        if let id { object["id"] = id }
        return try JSONSerialization.data(withJSONObject: object, options: .sortedKeys)
    }
}

extension EngineProtocolTests {
    /// [TC-MAC-701]
    @Test func personalVoice_commands_matchRust() throws {
        for (index, item) in VoiceFixture.commands.enumerated() {
            let raw = try EngineFrame.request(item.1, id: UInt64(index + 2))
            let canonical = try JSONSerialization.data(withJSONObject: JSONSerialization.jsonObject(with: raw), options: .sortedKeys)
            #expect(try canonical == VoiceFixture.line(item.0))
        }
        #expect(throws: (any Error).self) {
            try EngineProtocolCodec.encodeLine(.start(apiKey: "", targetLang: "en", monitorSpeakers: false,
                pipeline: .liveTranslate, personalVoice: VoiceFixture.config))
        }
    }

    /// [TC-MAC-702]
    @Test func personalVoice_events_matchRust() throws {
        let summary = PersonalVoiceProfileSummary(id: VoiceFixture.id, formatVersion: 1, createdAtUnix: 1800000000)
        let events: [String: FfiAppEvent] = [
            "preparing": .preparingVoice(stepMs: 160),
            "failed": .voicePreparationFailed(code: "timeout", message: "timeout"),
            "turn_fault": .voiceTurnFaulted(turnGen: 1, reason: "step_timeout", activeTier: 160, recommendedTier: 200),
            "worker_failed": .voiceWorkerFailed(code: "exited", message: "exited"),
            "record_result": .personalVoiceTaskResult(.init(taskID: "record", ok: true, profile: summary,
                errorCode: nil, previewArtifactID: nil, durationMs: nil)),
            "preview_result": .personalVoiceTaskResult(.init(taskID: "preview", ok: true, profile: nil,
                errorCode: nil, previewArtifactID: "preview", durationMs: 500)),
            "cancelled_result": .personalVoiceTaskResult(.init(taskID: "preview", ok: false, profile: nil,
                errorCode: "cancelled", previewArtifactID: nil, durationMs: nil)),
        ]
        for (name, event) in events {
            #expect(try EngineProtocolCodec.decodeLine(VoiceFixture.line(name)) == .event(event))
        }
    }
}

extension EngineProtocolTests {
    /// [TC-MAC-713]
    @Test func personalVoice_subprocess_cancelsThroughOpenPipe() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: directory) }
        let script = """
        import json, pathlib, sys, signal
        signal.alarm(6)
        root = pathlib.Path(sys.argv[1])
        assert json.loads(input())["req"]["cmd"] == "hello"
        print('{"id":1,"reply":{"hello":{"version":1,"capabilities":["personal_voice","personal_voice_names_v1"]}}}')
        req = json.loads(input())["req"]
        assert req["cmd"] == "personal_voice_preview"
        print('{"id":2,"reply":{"accepted":{"task_id":"preview"}}}')
        (root / "accepted").touch()
        assert json.loads(input()) == {"id":3,"req":{"cmd":"personal_voice_cancel","task_id":"preview"}}
        (root / "cancelled").touch()
        """
        let client = ProcessEngineClient(executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
                                         arguments: ["-u", "-c", script, directory.path])
        let task = Task { try await client.runPersonalVoiceTask(command: VoiceFixture.commands[4].1) }
        defer { task.cancel() }
        let accepted = directory.appendingPathComponent("accepted")
        for _ in 0..<300 {
            if FileManager.default.fileExists(atPath: accepted.path) { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        try #require(FileManager.default.fileExists(atPath: accepted.path))
        task.cancel()
        await #expect(throws: CancellationError.self) { try await task.value }
        #expect(FileManager.default.fileExists(atPath: directory.appendingPathComponent("cancelled").path))
    }
}

private final class CountingVoiceKeys: ProfileKeyStoring, Sendable {
    let reads = OSAllocatedUnfairLock(initialState: 0)
    func loadOrCreateProfileKey() throws -> String {
        reads.withLock { $0 += 1 }
        return VoiceFixture.key
    }
    func loadProfileKey() throws -> String? { try loadOrCreateProfileKey() }
    func deleteProfileKey() throws {}
    func hasProfileKey() -> Bool { true }
}

extension EngineProtocolTests {
    /// [TC-MAC-716]
    @Test func personalVoice_client_onlyAccessesKeysForAuthorizedTasks() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        var fixtures = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { fixtures.deleteLastPathComponent() }
        let script = """
        import json, pathlib, sys
        fixtures = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
        assert json.loads(input()) == fixtures["hello"]
        fixtures["compatible"]["reply"]["hello"]["capabilities"].append("personal_voice_names_v1")
        print(json.dumps(fixtures["compatible"]))
        req = json.loads(input())["req"]
        name = req["cmd"].removeprefix("personal_voice_")
        reply = fixtures[name + "_reply"]
        reply["id"] = 2
        print(json.dumps(reply))
        if name == "preview":
            assert (pathlib.Path(req["sample_dir"]) / "en.wav").is_file()
            folder = pathlib.Path(req["profile_dir"]) / "tasks" / req["task_id"]
            folder.mkdir()
            (folder / "preview.wav").write_bytes(b"sample")
            print(json.dumps(fixtures["preview_result"]))
        if name == "extract":
            assert req["consent_confirmed"]
            print(json.dumps(fixtures["record_result"]))
        """
        let engine = ProcessEngineClient(executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
            arguments: ["-u", "-c", script, fixtures.appendingPathComponent("tests/fixtures/engine-ipc/personal-voice.json").path])
        let keys = CountingVoiceKeys()
        let client = PersonalVoiceClient(engine: engine, keys: keys, profileRoot: root)
        let profiles = try await client.listProfiles()
        let status = try await client.checkRuntime()
        #expect(profiles.first?.id == VoiceFixture.id && status.ready)
        await #expect(throws: EngineTransportError.personalVoiceFailed(code: "consent_required")) {
            try await client.extractProfile(taskID: "record", consentConfirmed: false)
        }
        #expect(keys.reads.withLock { $0 } == 0)
        let folder = root.appendingPathComponent("tasks/record")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try Data([1]).write(to: folder.appendingPathComponent("recording.wav"))
        let profile = try await client.extractProfile(taskID: "record", consentConfirmed: true)
        #expect(profile == profiles.first)
        #expect(!FileManager.default.fileExists(atPath: folder.path))
        let url = try await client.renderPreview(taskID: "preview", sampleID: "en", profileID: profile.id,
                                                 profileVersion: 1, stepMs: 160)
        #expect(url == root.appendingPathComponent("tasks/preview/preview.wav"))
        PersonalVoiceClient.removePreview(url)
        try await client.deleteProfile(profileID: profile.id)
        #expect(keys.reads.withLock { $0 } == 2)
    }
}
