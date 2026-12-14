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
            .start(apiKey: "secret-key-123", targetLang: "en", inputDevice: nil, monitorSpeakers: false)
        )
        let startNilString = String(decoding: startNilMic, as: UTF8.self)
        #expect(startNilString.hasSuffix("\n"))
        let nilObject = try #require(
            JSONSerialization.jsonObject(with: startNilMic) as? [String: Any]
        )
        #expect(nilObject["voice_name"] == nil)
        #expect(nilObject["pipeline"] == nil)
        for (model, expected) in [(TranslationModel.livePrompt, "live-prompt"), (.liveTranslate, "live-translate")] {
            let command = EngineCommand.start(
                apiKey: "test-secret", targetLang: "en", inputDevice: nil, monitorSpeakers: false, pipeline: model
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
        #expect(nilObject["monitor_speakers"] as? Bool == false)

        let startCustomMic = try EngineProtocolCodec.encodeLine(
            .start(apiKey: "secret-key-456", targetLang: "ja", inputDevice: "USB Mic", monitorSpeakers: true)
        )
        let customObject = try #require(
            JSONSerialization.jsonObject(with: startCustomMic) as? [String: Any]
        )
        #expect(customObject["input_device"] as? String == "USB Mic")
        #expect(customObject["monitor_speakers"] as? Bool == true)
    }

    @Test func debugDescriptionsRedactAPIKey() {
        let secret = "test-only-api-key"
        let cmd = EngineCommand.start(
            apiKey: secret,
            targetLang: "en",
            inputDevice: "Mic",
            monitorSpeakers: false
        )
        let config = EngineSessionConfiguration(
            apiKey: secret,
            targetLang: "en",
            inputDevice: nil,
            monitorSpeakers: false
        )
        let payload = StartCommandPayload(
            apiKey: secret,
            targetLang: "en",
            inputDevice: "Mic",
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
        import os, sys, time
        sys.stdin.readline()
        os.close(0)
        print('{"failure":"stdin_closed"}', flush=True)
        time.sleep(5)
        """
        let client = ProcessEngineClient(
            executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
            arguments: ["-u", "-c", script]
        )
        let closed = DispatchSemaphore(value: 0)
        let session = try client.startSession(
            configuration: .init(apiKey: "test", targetLang: "en", inputDevice: nil, monitorSpeakers: false)
        ) { _, item in
            if item == .message(.failure(code: "stdin_closed")) {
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
        sys.stdin.readline()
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
                configuration: .init(apiKey: "test", targetLang: "en", inputDevice: nil, monitorSpeakers: false)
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
        import os, subprocess, sys
        sys.stdin.readline()
        subprocess.Popen(["/bin/sleep", "3"], stdin=subprocess.DEVNULL)
        for i in range(128):
            os.write(1, b'{"failure":"')
            os.write(1, str(i).encode() + b'"}\\n')
        os.write(1, b'{"failure":"tail"}')
        """
        let client = ProcessEngineClient(
            executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
            arguments: ["-u", "-c", script]
        )
        let collector = NotificationCollector()
        let session = try client.startSession(
            configuration: .init(apiKey: "test", targetLang: "en", inputDevice: nil, monitorSpeakers: false)
        ) { _, item in collector.append(item) }
        defer { withExtendedLifetime(session) {} }
        let items = await collector.waitUntilTerminated(timeoutSeconds: 2)
        let messages = (0..<128).map { EngineSessionNotification.message(.failure(code: String($0))) }
        try #require(items.count == messages.count + 2)
        #expect(items == messages + [.message(.failure(code: "tail")), .terminated(exitCode: 0)])
    }

    @Test func processEngineClientHandlesRealSubprocessDevicesAndChunkedSession() async throws {
        let pythonScript = """
        import json, sys, time
        for raw in sys.stdin:
            msg = json.loads(raw)
            cmd = msg.get("cmd")
            if cmd == "devices":
                out = json.dumps({"devices": {
                    "platform": "mac_os",
                    "physical_mics": [{"uid": "m1", "name": "Test Mic", "is_default": True}],
                    "virtual_mic_ready": True,
                    "default_mic_loopback": False,
                    "output_route": "headphones",
                    "aec_capability": "mac_os_voice_processing_io"
                }}) + "\\n"
                sys.stdout.write(out)
                sys.stdout.flush()
                break
            elif cmd == "start":
                assert msg.get("voice_name") == "Novel"
                assert msg.get("pipeline") == "live-translate"
                part = json.dumps({"SessionReady": {"target_lang": msg["target_lang"], "route": "Sonlo Virtual Mic", "aec_status": "active"}}) + "\\n"
                sys.stdout.write(part[:12])
                sys.stdout.flush()
                time.sleep(0.02)
                sys.stdout.write(part[12:])
                sys.stdout.flush()
            elif cmd == "down":
                sys.stdout.write(json.dumps({"StateChanged": {"state": "Translating", "state_label": "拾音与翻译中", "target_lang": "en"}}) + "\\n")
                sys.stdout.flush()
            elif cmd == "stop":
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
            apiKey: "test-key", targetLang: "en", inputDevice: nil,
            monitorSpeakers: false, pipeline: .liveTranslate
        )
        configuration.voice = GeminiVoice("Novel")
        let session = try client.startSession(configuration: configuration) { _, notification in
            collector.append(notification)
        }

        try session.send(.down)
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
                    inputDevice: nil,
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
