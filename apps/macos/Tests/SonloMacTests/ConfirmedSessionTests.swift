import Foundation
import Testing
@testable import SonloMacCore

@Suite("Confirmed session and launch preferences")
@MainActor
struct ConfirmedSessionTests {
    private func makeModel(_ defaults: EphemeralUserDefaults, _ client: any EngineClientControlling,
                           recovery: FakeLingerTimerScheduler = FakeLingerTimerScheduler()) -> AppModel {
        AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: defaults.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "fixture"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: client,
            recoveryTimerScheduler: recovery
        )
    }

    private func ready(_ lang: String = "en", voice: String = "null",
                       input: String = " A ", pipeline: String = "live-prompt",
                       modelID: String = "models/local") throws -> EngineIncomingMessage {
        let json = """
        {"SessionReady":{"target_lang":"\(lang)","route":"virtual","aec_status":"active",
        "confirmed":{"pipeline":"\(pipeline)","model_id":"\(modelID)","input_device":"\(input)",
        "monitor_speakers":false,"voice_name":\(voice)}}}
        """
        return try EngineProtocolCodec.decodeLine(Data(json.utf8))
    }

    private func drain() async {
        await withCheckedContinuation { continuation in
            DispatchQueue.main.async { continuation.resume() }
        }
    }

    @Test func wireValidatesConfigurationAndPreservesLegacyUnknowns() async throws {
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let engine = FakeEngineClient()
        let model = makeModel(defaults, engine)
        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        let legacy = FfiAppEvent.sessionReady(targetLang: "ja", route: "legacy", aecStatus: "unknown")
        session.emit(.message(.event(legacy)))
        await drain()
        #expect(model.confirmedSession?.targetLanguage == "ja")
        #expect(model.confirmedSession?.configuration == nil)
        #expect(model.targetLanguage == "en")
        #expect(throws: EngineProtocolError.unknownMessage) { try ready(voice: #""untrusted!""#) }
        #expect(throws: EngineProtocolError.unknownMessage) { try ready(pipeline: "unknown") }
        #expect(throws: EngineProtocolError.unknownMessage) { try ready(modelID: "  ") }
        model.restartSessionIfRunning()
        let next = try #require(engine.snapshotState().sessions.last)
        next.emit(.message(try ready(voice: #""Kore""#)))
        await drain()
        let config = try #require(model.confirmedSession?.configuration)
        #expect(config.pipeline == .livePrompt && config.modelID == "models/local")
        #expect(config.voice?.name == "Kore" && !config.monitorSpeakers)
        #expect(config.inputDevice == " A ")
        #expect(!model.needsSessionRestart)
    }

    @Test func connectingChangesSurviveConfirmationAndRecovery() async throws {
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let engine = FakeEngineClient()
        let model = makeModel(defaults, engine)
        engine.showInputs([FfiAudioDevice(uid: "uid-b", name: "B", isDefault: true, uidReliable: true)])
        await model.refreshDevices()
        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        #expect(model.confirmedSession == nil && model.hudLanguage == nil)
        model.selectMicrophone(uid: "uid-b")
        model.setMonitorSpeakers(true)
        model.setVoice(GeminiVoice("Kore"))
        #expect(model.needsSessionRestart)
        session.emit(.message(try ready()))
        session.emit(.message(.event(.sessionReady(targetLang: "ja", route: "duplicate", aecStatus: ""))))
        session.emit(.message(.event(.connectionStatus(degraded: true, message: "connection_degraded"))))
        await drain()
        #expect(model.confirmedSession?.configuration?.inputDevice == " A ")
        #expect(model.confirmedSession?.configuration?.voice == nil)
        #expect(model.activeRouteSummary == "virtual" && model.hudLanguage == "en")
        #expect(model.connectionDegradedMessage != nil)
        session.emit(.message(.event(.connectionStatus(degraded: false, message: "reconnected"))))
        await drain()
        #expect(model.connectionDegradedMessage == nil && model.needsSessionRestart)
        model.selectMicrophone(uid: nil)
        model.setMonitorSpeakers(false)
        #expect(!model.needsSessionRestartForAudioChange && model.needsSessionRestart)
        #expect(MenuBarPresentation(model: model).attentionItems.contains(.restartSessionForAudioChange))
        model.setVoice(nil)
        #expect(!model.needsSessionRestart && model.selectedInputDeviceName == nil)
        #expect(model.confirmedSession?.configuration?.inputDevice == " A ")
    }

    @Test func rejectedOrUnmatchedLanguageCannotChangeSessionOrDefaults() async throws {
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let engine = FakeEngineClient()
        let model = makeModel(defaults, engine)
        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        session.emit(.message(try ready()))
        session.emit(.message(.event(.languageChanged(targetLang: "ja", ready: false))))
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "", targetLang: "ja"))))
        await drain()
        #expect(model.hudLanguage == "en" && model.targetLanguage == "en")
        session.emit(.message(.event(.error(message: "session_error"))))
        session.emit(.message(.event(.languageChanged(targetLang: "ja", ready: true))))
        await drain()
        #expect(model.isSessionRunning && model.hudLanguage == "en")
        session.emit(.message(.event(.languageChanged(targetLang: "ja", ready: false))))
        session.emit(.message(.event(.languageChanged(targetLang: "fr", ready: true))))
        await drain()
        #expect(model.hudLanguage == "en")
        session.emit(.message(.event(.languageChanged(targetLang: "ja", ready: true))))
        await drain()
        #expect(model.hudLanguage == "ja" && model.targetLanguage == "en")
        #expect(UserDefaultsSettingsStore(userDefaults: defaults.defaults).load().targetLanguage == "en")
    }

    @Test func holdBlocksReplacementAndRetryFencesOldSession() async throws {
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let engine = FakeEngineClient()
        let model = makeModel(defaults, engine)
        engine.showInputs([FfiAudioDevice(uid: "uid-b", name: "B", isDefault: true, uidReliable: true)])
        await model.refreshDevices()
        model.startSession()
        let first = try #require(engine.snapshotState().sessions.first)
        first.emit(.message(try ready()))
        await drain()
        model.selectMicrophone(uid: "uid-b")
        model.handleHotkeyPressed()
        model.setDefaultModel(.liveTranslate)
        model.setTargetLanguage("ja")
        model.selectMicrophone(uid: nil)
        model.setMonitorSpeakers(true)
        model.setVoice(GeminiVoice("Kore"))
        model.restartSessionIfRunning()
        model.startSession()
        #expect(model.isPTTPressed && engine.snapshotState().sessions.count == 1)
        #expect(model.defaultModel == .livePrompt && model.targetLanguage == "en")
        #expect(model.selectedInputDeviceName == "B" && model.needsSessionRestart)
        #expect(UserDefaultsSettingsStore(userDefaults: defaults.defaults).load().selectedInputDeviceName == "B")
        #expect(model.confirmedSession?.configuration?.inputDevice == " A ")
        #expect(first.commands() == [.down])
        model.handleHotkeyReleased()
        model.selectMicrophone(uid: nil)
        #expect(!model.needsSessionRestart)
        #expect(model.selectedInputDeviceName == nil && !model.monitorSpeakers && model.geminiVoice == nil)
        model.setTargetLanguage("ja")
        try #require(engine.snapshotState().sessions.count == 2)
        #expect(first.commands() == [.down, .up, .stop])
        let second = try #require(engine.snapshotState().sessions.last)
        second.emit(.message(.failure(code: "audio_error")))
        await drain()
        #expect(!model.isSessionRunning && model.confirmedSession == nil)
        let error = try #require(model.lastErrorMessage)
        await model.refreshDevices()
        #expect(model.lastErrorMessage == error)
        engine.startError = EngineTransportError.launchFailed("private")
        model.startSession()
        #expect(!model.isSessionRunning && model.targetLanguage == "ja" && model.lastErrorMessage != nil)
        engine.startError = nil
        model.startSession()
        let retry = try #require(engine.snapshotState().sessions.last)
        #expect(engine.snapshotState().configs.last?.targetLang == "ja")
        retry.emit(.message(try ready("ja")))
        retry.emit(.message(.event(.connectionStatus(degraded: true, message: "connection_degraded"))))
        first.emit(.message(try ready()))
        first.emit(.message(.event(.error(message: "audio_error"))))
        first.emit(.message(.event(.connectionStatus(degraded: false, message: "reconnected"))))
        first.emit(.message(.event(.sessionStopped(turnsCompleted: 9))))
        second.emit(.message(.failure(code: "audio_error")))
        second.emit(.terminated(exitCode: 2))
        await drain()
        #expect(model.hudLanguage == "ja" && model.targetLanguage == "ja" && model.turnsCompleted == 0)
        #expect(model.connectionDegradedMessage != nil && model.lastErrorMessage == nil)
        model.setVoice(GeminiVoice("Kore"))
        model.handleHotkeyPressed()
        model.handleSystemSafetyEvent(.screenLocked)
        #expect(retry.commands().last == .lock)
        #expect(!model.isSessionRunning && !model.isPTTPressed && !model.needsSessionRestart)
        #expect(model.confirmedSession == nil && model.connectionDegradedMessage == nil)
        #expect(model.geminiVoice?.name == "Kore" && model.targetLanguage == "ja")
    }

    @Test(arguments: ["", "   "])
    func blankInputKeepsConfirmedConfiguration(_ input: String) async throws {
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let engine = FakeEngineClient()
        let model = makeModel(defaults, engine)
        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        session.emit(.message(try ready("ja", voice: #""Kore""#, input: input)))
        await drain()
        let config = try #require(model.confirmedSession?.configuration)
        #expect(config.inputDevice == nil && model.hudLanguage == "ja")
        #expect(config.voice?.name == "Kore" && !config.monitorSpeakers)
        #expect(config.pipeline == .livePrompt && config.modelID == "models/local")
    }

    @Test func heldMicrophoneChoiceAppliesOnlyAfterManualRestart() async throws {
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let engine = FakeEngineClient()
        let model = makeModel(defaults, engine)
        engine.showInputs([FfiAudioDevice(uid: "uid-b", name: "B", isDefault: true, uidReliable: true)])
        await model.refreshDevices()
        model.startSession()
        let first = try #require(engine.snapshotState().sessions.first)
        first.emit(.message(try ready()))
        await drain()
        model.handleHotkeyPressed()
        model.selectMicrophone(uid: "uid-b")
        #expect(model.inputDeviceSelection == .systemDefault && !model.needsSessionRestart)
        model.handleHotkeyReleased()
        model.selectMicrophone(uid: "uid-b")
        #expect(first.commands() == [.down, .up])
        #expect(engine.snapshotState().sessions.count == 1 && model.needsSessionRestart)
        #expect(model.confirmedSession?.configuration?.inputDevice == " A ")
        model.restartSessionIfRunning()
        #expect(first.commands() == [.down, .up, .stop])
        #expect(engine.snapshotState().configs.last?.inputDeviceUID == "uid-b")
        #expect(model.confirmedSession == nil)
        let second = try #require(engine.snapshotState().sessions.last)
        second.emit(.message(try ready(input: "B")))
        await drain()
        #expect(model.confirmedSession?.configuration?.inputDevice == "B" && !model.needsSessionRestart)
    }

    @Test(arguments: [true, false])
    func unexpectedExitReplacesEarlierAlert(_ blockedLanguageChange: Bool) async throws {
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let engine = FakeEngineClient()
        let recovery = FakeLingerTimerScheduler()
        let model = makeModel(defaults, engine, recovery: recovery)
        model.startSession()
        for delay in [1.0, 2.0, 4.0] {
            let previous = try #require(engine.snapshotState().sessions.last)
            previous.emit(.terminated(exitCode: 37))
            await drain()
            #expect(model.lastErrorMessage?.contains("37") == true)
            try #require(recovery.hasPendingTimer && recovery.scheduledDurations.last == delay)
            recovery.fire()
        }
        try #require(engine.snapshotState().sessions.count == 4)
        let session = try #require(engine.snapshotState().sessions.last)
        session.emit(.message(try ready()))
        await drain()
        if blockedLanguageChange {
            model.handleHotkeyPressed()
            model.setTargetLanguage("ja")
        } else {
            session.emit(.message(.event(.error(message: "session_error"))))
            await drain()
        }
        let earlier = try #require(model.lastErrorMessage)
        #expect(model.isSessionRunning)
        session.emit(.terminated(exitCode: 37))
        await drain()
        #expect(!model.isSessionRunning && !model.isPTTPressed && model.confirmedSession == nil)
        let exitAlert = try #require(model.lastErrorMessage)
        #expect(exitAlert != earlier && exitAlert.contains("37"))
        await model.refreshDevices()
        #expect(model.lastErrorMessage == exitAlert)
    }

    @Test func disconnectedClearsEffectiveSessionAndPress() async throws {
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let engine = FakeEngineClient()
        let model = makeModel(defaults, engine)
        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        session.emit(.message(try ready()))
        session.emit(.message(.event(.connectionStatus(degraded: true, message: "connection_degraded"))))
        await drain()
        model.setMonitorSpeakers(true)
        model.handleHotkeyPressed()
        session.emit(.message(.event(.stateChanged(state: .disconnected, stateLabel: "", targetLang: "ja"))))
        session.emit(.message(try ready()))
        await drain()
        #expect(!model.isSessionRunning && !model.isPTTPressed && model.confirmedSession == nil)
        #expect(model.connectionDegradedMessage == nil && !model.needsSessionRestart)
        #expect(model.monitorSpeakers && model.targetLanguage == "en")
    }

    @Test func processBurstReachesModelInOrderBeforeTerminalExit() async throws {
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let script = """
        import json, sys
        \(EngineHelperScript.hello)
        command = request(2)['cmd']
        if command == 'devices':
            reply(2, devices=dict(platform='mac_os',physical_mics=[],virtual_mic_ready=False,
                default_mic_loopback=False,output_route='built_in_speaker',aec_capability='mac_os_voice_processing_io'))
            sys.exit(0)
        assert command == 'start'
        reply(2, started={})
        print(json.dumps({'SessionReady':dict(target_lang='en',route='fixture',aec_status='active')}))
        for i in range(128):
            print(json.dumps({'LanguageChanged':dict(target_lang='ja',ready=False)}))
            print(json.dumps({'LanguageChanged':dict(target_lang='ja',ready=True)}))
        print(json.dumps({'LanguageChanged':dict(target_lang='fr',ready=False)}))
        print(json.dumps({'LanguageChanged':dict(target_lang='fr',ready=True)}))
        print(json.dumps({'TurnCompleted':dict(turn_gen=1,turns_completed=128)}))
        assert request(3) == {'cmd':'down'}
        reply(3, ok={})
        print(json.dumps({'Error':dict(message='audio_error')}))
        print(json.dumps({'SessionStopped':dict(turns_completed=129)}),end='')
        sys.exit(3)
        """
        let client = ProcessEngineClient(executableURLProvider: { URL(fileURLWithPath: "/usr/bin/python3") },
                                         arguments: ["-u", "-c", script])
        let model = makeModel(defaults, client)
        model.startSession()
        defer { model.stopSession() }
        let deadline = ContinuousClock.now + .seconds(5)
        while model.turnsCompleted != 128 && model.isSessionRunning && ContinuousClock.now < deadline { await Task.yield() }
        #expect(model.turnsCompleted == 128 && model.targetLanguage == "en" && model.hudLanguage == "fr")
        model.handleHotkeyPressed()
        while model.isSessionRunning && ContinuousClock.now < deadline { await Task.yield() }
        #expect(!model.isSessionRunning && model.turnsCompleted == 129 && !model.isPTTPressed)
        #expect(model.confirmedSession == nil && model.lastErrorMessage == SessionFailureMapper.chineseMessage(forSafeCode: "audio_error"))
        await model.refreshDevices()
        #expect(model.lastErrorMessage == SessionFailureMapper.chineseMessage(forSafeCode: "audio_error"))
    }
}
