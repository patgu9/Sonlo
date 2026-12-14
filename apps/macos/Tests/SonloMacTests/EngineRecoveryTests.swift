import AppKit
import Darwin
import Foundation
import Testing
@testable import SonloMacCore

@MainActor
private final class RecoveryClock: LingerTimerScheduling {
    private var now = 0
    private(set) var deadline: Int?
    private(set) var callback: (@MainActor () -> Void)?

    func schedule(after seconds: TimeInterval, action: @escaping @MainActor () -> Void) {
        deadline = now + Int(seconds * 1000)
        callback = action
    }

    func cancel() {
        deadline = nil
        callback = nil
    }

    func advance(_ milliseconds: Int) {
        now += milliseconds
        guard let deadline, now >= deadline else { return }
        let fire = callback
        cancel()
        fire?()
    }
}

@MainActor
private final class Fixture {
    let defaults = EphemeralUserDefaults()
    let timer = RecoveryClock()
    let fake = FakeEngineClient()
    let mic = FakeMicrophonePermissionProvider()
    let model: AppModel

    init(_ client: (any EngineClientControlling)? = nil) {
        model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: defaults.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "fixture"),
            microphonePermissionProvider: mic,
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            modifierPermissionProvider: FakeModifierMonitoringPermissionProvider(),
            engineClient: client ?? fake,
            recoveryTimerScheduler: timer
        )
    }

    func cleanup() {
        model.handleSystemSafetyEvent(.appWillTerminate)
        defaults.cleanup()
    }

    func flush() async {
        await withCheckedContinuation { continuation in
            DispatchQueue.main.async { continuation.resume() }
        }
    }

    var sessions: [FakeEngineSessionHandle] { fake.snapshotState().sessions }
}

@MainActor
@Suite(.serialized)
struct EngineRecoveryTests {
    private let ready = EngineSessionNotification.message(.event(
        .sessionReady(targetLang: "en", route: "test", aecStatus: "active")
    ))

    @Test func readyBeforeDeadlineInvalidatesEvenQueuedTimeout() async throws {
        let f = Fixture()
        defer { f.cleanup() }
        f.model.startSession()
        let timeout = try #require(f.timer.callback)
        f.timer.advance(14999)
        let session = try #require(f.sessions.first)
        #expect(session.commands().isEmpty)
        session.emit(ready)
        await f.flush()
        #expect(f.timer.deadline == nil)
        f.timer.advance(1)
        timeout()
        #expect(f.model.transportState == .ready)
        #expect(session.commands().isEmpty)
    }

    @Test func timeoutIgnoresOtherEventsAndUsesLatestSettingsAtRetry() async throws {
        let f = Fixture()
        defer { f.cleanup() }
        let model = f.model
        model.startSession()
        let old = try #require(f.sessions.first)
        old.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "", targetLang: "en"))))
        old.emit(.message(.event(.error(message: "session_error"))))
        await f.flush()
        f.timer.advance(14999)
        #expect(old.commands().isEmpty)
        f.timer.advance(1)
        #expect(old.commands() == [.stop])
        old.emit(ready)
        old.emit(.terminated(exitCode: 1))
        await f.flush()
        model.setDefaultModel(.liveTranslate)
        model.setVoice(GeminiVoice("Kore"))
        model.setTargetLanguage("ja")
        model.setMonitorSpeakers(true)
        await model.refreshDevices()
        model.selectMicrophone(uid: "mic-2")
        #expect(model.saveAPIKey("replacement"))
        f.timer.advance(999)
        #expect(f.sessions.count == 1)
        let retry = try #require(f.timer.callback)
        f.timer.advance(1)
        retry()
        #expect(f.sessions.count == 2)
        let config = try #require(f.fake.snapshotState().configs.last)
        #expect(config.pipeline == .liveTranslate && config.voice == GeminiVoice("Kore"))
        #expect(config.targetLang == "ja" && config.apiKey == "replacement")
        #expect(config.monitorSpeakers && config.inputDeviceUID == "mic-2")
    }

    @Test func zeroExitAndReadyCrashStormExhaustBudgetUntilManualStart() async throws {
        let f = Fixture()
        defer { f.cleanup() }
        f.model.startSession()
        for (index, delay) in [1000, 2000, 4000, 0].enumerated() {
            let session = try #require(f.sessions.last)
            session.emit(ready)
            session.emit(.terminated(exitCode: Int32(index)))
            await f.flush()
            if delay == 0 { break }
            try #require(f.model.isSessionRunning)
            #expect(f.model.statusLabel.contains("恢复"))
            f.timer.advance(delay - 1)
            #expect(f.sessions.count == index + 1)
            f.timer.advance(1)
            #expect(f.sessions.count == index + 2)
        }
        #expect(!f.model.isSessionRunning && f.model.lastErrorMessage != nil)
        f.timer.advance(60000)
        #expect(f.sessions.count == 4)
        f.model.startSession()
        #expect(f.sessions.count == 5)
        f.sessions.last?.emit(.terminated(exitCode: 0))
        await f.flush()
        f.timer.advance(1000)
        #expect(f.sessions.count == 6)
    }

    @Test func manualRestartAfterThirdRecoveryRestoresInitialPressAndFirstDelay() async throws {
        for action in 0...2 {
            let f = Fixture()
            defer { f.cleanup() }
            let model = f.model
            model.startSession()
            for delay in [1000, 2000, 4000] {
                f.sessions.last?.emit(.terminated(exitCode: 1))
                await f.flush()
                f.timer.advance(delay)
                f.sessions.last?.emit(ready)
                await f.flush()
            }
            try #require(f.sessions.count == 4 && model.transportState == .ready)
            switch action {
            case 0: model.restartSessionIfRunning()
            case 1: model.setDefaultModel(.liveTranslate)
            default: model.setTargetLanguage("ja")
            }
            try #require(f.sessions.count == 5)
            #expect(model.statusLabel == TransportState.connecting.canonicalLabel)
            let fresh = f.sessions[4]
            model.handleHotkeyPressed()
            #expect(fresh.commands() == [.down])
            model.handleHotkeyReleased()
            fresh.emit(.terminated(exitCode: 1))
            await f.flush()
            f.timer.advance(999)
            #expect(f.sessions.count == 5)
            f.timer.advance(1)
            #expect(f.sessions.count == 6)
        }
    }

    @Test func cancellationInvalidatesPendingRetryEvenAfterNewStart() async throws {
        for event: SystemSafetyEvent? in [nil, .screenLocked, .systemSleep, .userSessionResigned, .appWillTerminate] {
            let f = Fixture()
            defer { f.cleanup() }
            f.model.startSession()
            f.sessions.first?.emit(.terminated(exitCode: 0))
            await f.flush()
            let retry = try #require(f.timer.callback)
            if let event { f.model.handleSystemSafetyEvent(event) } else { f.model.toggleSession() }
            if event == .screenLocked { #expect(f.model.lastNoticeMessage != nil) }
            retry()
            #expect(!f.model.isSessionRunning && f.sessions.count == 1)
            if event != .appWillTerminate {
                f.model.startSession()
                f.sessions.last?.emit(.terminated(exitCode: 0))
                await f.flush()
                retry()
                #expect(f.sessions.count == 2)
                f.timer.advance(1000)
                #expect(f.sessions.count == 3)
            }
        }
    }

    @Test func terminalMessagesAndLostPrerequisitesPreventRestart() async throws {
        for message: EngineIncomingMessage in [
            .event(.error(message: "invalid_config")), .failure(code: "invalid_config"),
            .event(.sessionStopped(turnsCompleted: 2)),
        ] {
            let f = Fixture()
            defer { f.cleanup() }
            f.model.startSession()
            let session = try #require(f.sessions.first)
            session.emit(.message(message))
            session.emit(.terminated(exitCode: 1))
            await f.flush()
            #expect(session.commands() == [.stop])
            #expect(!f.model.isSessionRunning && f.timer.deadline == nil)
        }
        for cause in 0...2 {
            let f = Fixture()
            defer { f.cleanup() }
            f.model.startSession()
            f.sessions.first?.emit(.terminated(exitCode: 2))
            await f.flush()
            try #require(f.model.isSessionRunning)
            f.model.handleHotkeyPressed()
            switch cause {
            case 0: f.mic.state = .denied
            case 1: f.model.deleteAPIKey()
            default: f.fake.startError = EngineTransportError.launchFailed("test")
            }
            f.timer.advance(1000)
            #expect(!f.model.isSessionRunning && f.timer.deadline == nil && f.sessions.count == 1)
            #expect(f.model.transportState == .disconnected)
            #expect(f.model.statusLabel == TransportState.disconnected.canonicalLabel)
            if cause != 1 { #expect(f.model.lastErrorMessage != nil) }
            f.model.setTargetLanguage("ja")
            #expect(f.model.targetLanguage == "ja")
        }
    }

    @Test func holdDuringCrashBackoffOrReconnectRequiresFreshPress() async throws {
        for stage in 0...2 {
            let f = Fixture()
            defer { f.cleanup() }
            let model = f.model
            model.setDefaultModel(.liveTranslate)
            model.setVoice(GeminiVoice("Kore"))
            model.startSession()
            let first = try #require(f.sessions.first)
            if stage == 0 {
                model.handleHotkeyPressed()
                #expect(first.commands() == [.down])
            }
            first.emit(.terminated(exitCode: 1))
            await f.flush()
            if stage == 1 { model.handleHotkeyPressed() }
            f.timer.advance(1000)
            try #require(f.sessions.count == 2)
            let next = f.sessions[1]
            next.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "", targetLang: "en"))))
            first.emit(ready)
            first.emit(.message(.failure(code: "invalid_config")))
            await f.flush()
            model.handleHotkeyPressed()
            #expect(!model.isPTTPressed && model.lastErrorMessage == nil)
            #expect(model.transportState == .connecting && model.statusLabel.contains("恢复"))
            next.emit(ready)
            await f.flush()
            model.handleHotkeyPressed()
            model.setDefaultModel(.livePrompt)
            model.setTargetLanguage("ja")
            #expect(model.defaultModel == .liveTranslate && model.targetLanguage == "en")
            #expect(model.geminiVoice == GeminiVoice("Kore"))
            model.handleHotkeyReleased()
            #expect(next.commands().isEmpty)
            model.handleHotkeyPressed()
            #expect(next.commands() == [.down])
        }
    }

    @Test func mutedHoldDisablesMenuSwitchesUntilRelease() async throws {
        let f = Fixture()
        defer { f.cleanup() }
        f.model.startSession()
        f.sessions.first?.emit(.terminated(exitCode: 1))
        await f.flush()
        f.model.handleHotkeyPressed()
        let controller = MenuBarController(model: f.model, onOpenSettingsSection: { _ in })
        let menu = controller.menu
        controller.menuWillOpen(menu)
        let items = menu.items.filter {
            $0.identifier == MenuBarItemIdentifier.languageMenu || $0.identifier == MenuBarItemIdentifier.modelMenu
        }.flatMap { $0.submenu?.items ?? [] }
        let options = items.filter { $0.representedObject != nil }
        try #require(options.contains { $0.representedObject is TranslationModel })
        try #require(options.contains { $0.representedObject is String })
        #expect(options.allSatisfy { !$0.isEnabled })
        f.model.handleHotkeyReleased()
        await f.flush()
        #expect(options.allSatisfy { $0.isEnabled })
        controller.menuDidClose(menu)
    }

    @Test func interruptedAndShortWritesSendEachByteOnce() {
        let payload = Data("start\n".utf8)
        var sent = Data()
        var sizes = [2, 1, 3].makeIterator()
        var interrupted = false
        let complete = writeAll(payload) { bytes in
            if !interrupted {
                interrupted = true
                errno = EINTR
                return -1
            }
            guard let size = sizes.next(), size <= bytes.count else { return 0 }
            sent.append(contentsOf: bytes.prefix(size))
            return size
        }
        #expect(complete)
        #expect(sent == payload)
    }

    @Test func writeBudgetIncludesInterruptsAndPartialProgress() {
        for result in [-1, 1] {
            var calls = 0
            let complete = writeAll(Data(repeating: 1, count: 17)) { _ in
                calls += 1
                errno = EINTR
                return calls > 16 ? 0 : result
            }
            #expect(!complete && calls == 16)
        }
        let exact = writeAll(Data(repeating: 1, count: 16)) { _ in 1 }
        #expect(exact)
        for (result, code) in [(0, EINTR), (-1, EAGAIN), (-1, EPIPE), (2, EINTR), (-2, EINTR)] {
            var calls = 0
            let complete = writeAll(Data([1])) { _ in
                calls += 1
                errno = code
                return result
            }
            #expect(!complete && calls == 1)
        }
    }

    private func waitUntil(_ condition: () -> Bool) async throws {
        let deadline = ContinuousClock.now + .seconds(3)
        while !condition(), ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        try #require(condition())
    }

    @Test func failedReleaseLockAndStopSignalBeforeForcedExit() async throws {
        for action in ["up", "lock", "stop"] {
            let helper = Helper("closed")
            defer { helper.cleanup() }
            let f = Fixture(helper.client)
            defer { f.cleanup() }
            f.model.startSession()
            try await waitUntil { f.model.transportState == .ready }
            f.model.handleHotkeyPressed()
            try await waitUntil { f.model.hudLanguage == "ja" }
            #expect(f.model.targetLanguage == "en")
            let pid = try #require(helper.pids.first)
            let start = ContinuousClock.now
            switch action {
            case "up": f.model.handleHotkeyReleased()
            case "lock": f.model.handleSystemSafetyEvent(.screenLocked)
            default: f.model.stopSession()
            }
            #expect(!f.model.isSessionRunning)
            try await waitUntil { helper.lines.contains("TERM") || helper.gone(pid) }
            #expect(helper.lines.contains("TERM") && !helper.gone(pid))
            try await waitUntil { helper.gone(pid) }
            #expect(ContinuousClock.now - start >= .milliseconds(490))
        }
    }

    @Test func gracefulLockAndStopAllowExitWithoutSignal() async throws {
        for lock in [false, true] {
            let helper = Helper("graceful")
            defer { helper.cleanup() }
            let f = Fixture(helper.client)
            defer { f.cleanup() }
            f.model.startSession()
            try await waitUntil { f.model.transportState == .ready }
            let pid = try #require(helper.pids.first)
            if lock { f.model.handleSystemSafetyEvent(.screenLocked) } else { f.model.stopSession() }
            try await waitUntil { helper.gone(pid) }
            #expect(helper.lines.contains(lock ? "lock" : "stop"))
            #expect(!helper.lines.contains("TERM"))
        }
    }

    @Test func hungProcessesDieAfterGraceAndQuitDrainsRetiringChildren() async throws {
        let helper = Helper("hang")
        defer { helper.cleanup() }
        let f = Fixture(helper.client)
        defer { f.cleanup() }
        f.model.startSession()
        try await waitUntil { helper.pids.count == 1 }
        let first = helper.pids[0]
        let start = ContinuousClock.now
        f.timer.advance(15000)
        try await waitUntil { helper.gone(first) }
        #expect(ContinuousClock.now - start >= .milliseconds(490))
        f.timer.advance(1000)
        try await waitUntil { helper.pids.count == 2 }
        f.model.stopSession()
        f.model.startSession()
        try await waitUntil { helper.pids.count == 3 }
        let quit = ContinuousClock.now
        f.model.handleSystemSafetyEvent(.appWillTerminate)
        #expect(ContinuousClock.now - quit < .seconds(1.5))
        #expect(helper.pids.allSatisfy { helper.gone($0) })
    }

    @Test func fullStartupPipeFailsPromptlyAndQuitReapsChild() async throws {
        let helper = Helper("blocked")
        defer { helper.cleanup() }
        let uid = String(repeating: "x", count: 2_000_000)
        let f = Fixture(StartupPipeClient(process: helper.client, uid: uid))
        defer { f.cleanup() }
        await f.model.refreshDevices()
        f.model.selectMicrophone(uid: uid)
        #expect(f.model.inputDeviceSelection == .fixed(uid: uid, name: "USB"))
        let start = ContinuousClock.now
        f.model.startSession()
        try await waitUntil { !f.model.isSessionRunning }
        #expect(ContinuousClock.now - start < .seconds(1))
        #expect(!f.model.isSessionRunning && f.model.lastErrorMessage != nil)
        f.model.handleSystemSafetyEvent(.appWillTerminate)
        let pid = try #require(helper.pids.first)
        #expect(helper.gone(pid))
    }

    @Test func processReadyStormAndTerminalOutputStayOrdered() async throws {
        for mode in ["storm", "config", "stopped"] {
            let helper = Helper(mode)
            defer { helper.cleanup() }
            let f = Fixture(helper.client)
            defer { f.cleanup() }
            f.model.startSession()
            if mode == "storm" {
                for (index, delay) in [1000, 2000, 4000].enumerated() {
                    try await waitUntil { f.timer.deadline == [1000, 3000, 7000][index] }
                    #expect(helper.pids.count == index + 1)
                    f.timer.advance(delay)
                }
            }
            try await waitUntil { !f.model.isSessionRunning }
            #expect(f.timer.deadline == nil)
            #expect(helper.pids.count == (mode == "storm" ? 4 : 1))
            #expect((f.model.lastErrorMessage != nil) == (mode != "stopped"))
            if mode == "stopped" { #expect(f.model.turnsCompleted == 3) }
        }
    }

    @Test func processRecoveryPreservesWireSettingsAndMutesHeldKey() async throws {
        let helper = Helper("talk")
        defer { helper.cleanup() }
        let f = Fixture(helper.client)
        defer { f.cleanup() }
        let model = f.model
        model.setDefaultModel(.liveTranslate)
        model.setVoice(GeminiVoice("Kore"))
        model.startSession()
        try await waitUntil { model.transportState == .ready }
        model.handleHotkeyPressed()
        try await waitUntil { f.timer.deadline == 1000 }
        f.timer.advance(1000)
        try await waitUntil { model.transportState == .ready }
        f.timer.advance(15000)
        model.handleHotkeyPressed()
        model.handleHotkeyReleased()
        model.handleHotkeyPressed()
        model.handleSystemSafetyEvent(.screenLocked)
        try await waitUntil { helper.lines.last == "lock" }
        #expect(helper.lines.filter { Int32($0) == nil } == [
            "live-translate Kore", "down", "live-translate Kore", "down", "lock",
        ])
    }
}

private struct StartupPipeClient: EngineClientControlling, EngineShutdownHandling {
    func shutdown() { process.shutdown() }

    let process: ProcessEngineClient
    let uid: String

    func queryDevices() async throws -> FfiDeviceSnapshot {
        let engine = FakeEngineClient()
        engine.showInputs([FfiAudioDevice(uid: uid, name: "USB", isDefault: true, uidReliable: true)])
        return try await engine.queryDevices()
    }

    func startSession(configuration: EngineSessionConfiguration,
                      onNotification: @escaping @Sendable (UUID, EngineSessionNotification) -> Void) throws -> any EngineSessionHandling {
        try process.startSession(configuration: configuration, onNotification: onNotification)
    }
}

private struct Helper {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    let client: ProcessEngineClient

    init(_ mode: String) {
        let script = #"""
        import sys, os, json, signal, time
        mode, path = sys.argv[1:]
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        signal.alarm(8)
        def log(value):
            with open(path, 'a', encoding='utf-8') as output:
                print(value, file=output)
        \#(EngineHelperScript.hello)
        if mode == 'blocked':
            log(os.getpid())
            time.sleep(5)
            sys.exit()
        msg = request(2)
        assert msg['cmd'] == 'start'
        log(os.getpid())
        if mode == 'hang':
            time.sleep(6)
        elif mode == 'config':
            reply(2, failure='invalid_config')
        elif mode == 'stopped':
            reply(2, started={})
            print('{"SessionStopped":{"turns_completed":3}}')
        else:
            reply(2, started={})
            if mode in ('closed', 'graceful'):
                signal.signal(signal.SIGTERM, lambda *_: log('TERM'))
            log(msg.get('pipeline','') + ' ' + msg.get('voice_name',''))
            print('{"SessionReady":{"target_lang":"en","route":"test","aec_status":"active"}}')
            if mode == 'closed':
                if request(3) == {'cmd':'down'}:
                    os.close(0)
                    reply(3, ok={})
                    print('{"LanguageChanged":{"target_lang":"ja","ready":false}}')
                    print('{"LanguageChanged":{"target_lang":"ja","ready":true}}')
                    time.sleep(6)
            if mode == 'graceful':
                log(request(3)['cmd'])
                reply(3, ok={})
                sys.stdin.read()
                log('EOF')
            if mode == 'talk':
                for n, line in enumerate(sys.stdin, 3):
                    frame = json.loads(line)
                    assert frame['id'] == n
                    cmd = frame['req']['cmd']
                    reply(n, ok={})
                    log(cmd)
                    with open(path, encoding='utf-8') as trace:
                        if trace.read().count('Kore') == 1 or cmd == 'lock':
                            break
        """#
        client = ProcessEngineClient(
            executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
            arguments: ["-u", "-c", script, mode, url.path]
        )
    }

    var lines: [String] {
        (try? String(contentsOf: url, encoding: .utf8))?.split(separator: "\n").map(String.init) ?? []
    }

    var pids: [Int32] { lines.compactMap { Int32($0) }.filter { $0 > 1 } }

    func gone(_ pid: Int32) -> Bool { kill(pid, 0) == -1 && errno == ESRCH }

    func cleanup() {
        try? FileManager.default.removeItem(at: url)
    }
}
