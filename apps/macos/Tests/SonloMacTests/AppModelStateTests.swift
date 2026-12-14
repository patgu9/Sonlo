import Foundation
import Testing
@testable import SonloMacCore

@Suite("AppModel State Machine, Stale Event Isolation & Failure Recovery")
struct AppModelStateTests {
    @MainActor
    @Test func quietLaunchDoesNotPromptMicOrStartCapture() {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let mic = FakeMicrophonePermissionProvider(state: .notDetermined)
        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()

        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "test-key"),
            microphonePermissionProvider: mic,
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        #expect(mic.requestCallCount == 0)
        #expect(engine.snapshotState().configs.isEmpty)
        #expect(model.isSessionRunning == false)
        #expect(model.transportState == .disconnected)
        #expect(model.statusLabel == TransportState.disconnected.canonicalLabel)
        #expect(model.shouldShowHUD == false)
    }

    /// [TC-MAC-606]
    @MainActor
    @Test func refresh_failedExchange_keepsSnapshotAndAllowsRetry() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "valid-gemini-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        await model.refreshDevices()
        let previous = model.physicalMics
        let success = engine.devicesResult
        var messages = Set<String>()
        for code in ["engine_incompatible", "engine_timeout", "engine_protocol_error"] {
            engine.devicesResult = .failure(EngineTransportError.deviceQueryFailed(code))
            await model.refreshDevices()
            #expect(model.physicalMics == previous && !previous.isEmpty)
            let message = try #require(model.lastErrorMessage)
            #expect(containsChinese(message) && !message.contains(code))
            messages.insert(message)
        }
        #expect(messages.count == 3)
        engine.devicesResult = success
        await model.refreshDevices()
        #expect(model.lastErrorMessage == nil)
    }

    @MainActor
    @Test func fullHoldToTalkSessionLifecycleAndLiveTranscript() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "valid-gemini-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        await model.refreshDevices()
        #expect(model.virtualMicReady == true)
        #expect(model.physicalMics.count == 2)

        model.startSession()
        #expect(model.isSessionRunning == true)
        #expect(model.transportState == .connecting)

        let session = try #require(engine.snapshotState().sessions.first)
        session.emit(.message(.event(.sessionReady(targetLang: "en", route: "Sonlo Virtual Mic", aecStatus: "voice_processing_io"))))
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        #expect(model.transportState == .ready)
        #expect(model.activeRouteSummary == "Sonlo Virtual Mic")
        #expect(model.activeAECStatus == "voice_processing_io")
        #expect(model.shouldShowHUD == true)

        hotkey.simulatePress()
        #expect(model.isPTTPressed == true)
        #expect(session.commands().contains(.down))

        session.emit(.message(.event(.stateChanged(state: .translating, stateLabel: "拾音与翻译中", targetLang: "en"))))
        session.emit(.message(.event(.transcriptUpdate(turnGen: 2, isInput: true, text: "大家好", languageCode: "zh-CN", finished: false))))
        session.emit(.message(.event(.transcriptUpdate(turnGen: 2, isInput: false, text: "Hello everyone", languageCode: "en", finished: false))))
        await Task.yield()

        #expect(model.transportState == .translating)
        #expect(model.transcript.turnGen == 2)
        #expect(model.transcript.inputText == "大家好")
        #expect(model.transcript.outputText == "Hello everyone")

        session.emit(.message(.event(.transcriptUpdate(turnGen: 1, isInput: false, text: "Stale text", languageCode: "en", finished: true))))
        await Task.yield()
        #expect(model.transcript.outputText == "Hello everyone")

        hotkey.simulateRelease()
        #expect(model.isPTTPressed == false)
        #expect(session.commands().contains(.up))

        session.emit(.message(.event(.turnCompleted(turnGen: 2, turnsCompleted: 1))))
        await Task.yield()
        #expect(model.turnsCompleted == 1)

        model.stopSession()
        #expect(session.commands().contains(.stop))
        #expect(model.isSessionRunning == false)
        #expect(model.transportState == .disconnected)
        #expect(model.shouldShowHUD == false)
    }

    @MainActor
    @Test func ignoresStaleEventsFromPreviousSessionAndRecoversFromFailure() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "valid-gemini-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        model.startSession()
        let firstSession = try #require(engine.snapshotState().sessions.first)
        firstSession.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        hotkey.simulatePress()
        #expect(model.isPTTPressed == true)

        firstSession.emit(.message(.failure(code: "virtual_mic_not_ready")))
        await Task.yield()

        #expect(model.isSessionRunning == false)
        #expect(model.isPTTPressed == false)
        #expect(model.transportState == .disconnected)
        #expect(model.lastErrorMessage != nil)
        #expect(!(model.lastErrorMessage ?? "").isEmpty)

        model.startSession()
        let sessions = engine.snapshotState().sessions
        #expect(sessions.count == 2)
        let secondSession = try #require(sessions.last)
        secondSession.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        #expect(model.isSessionRunning == true)
        #expect(model.transportState == .ready)
        #expect(model.lastErrorMessage == nil)

        firstSession.emit(.message(.event(.stateChanged(state: .disconnected, stateLabel: "未连接", targetLang: "en"))))
        firstSession.emit(.message(.failure(code: "stale_crash")))
        firstSession.emit(.terminated(exitCode: 1))
        await Task.yield()

        #expect(model.isSessionRunning == true)
        #expect(model.transportState == .ready)
        #expect(model.lastErrorMessage == nil)
    }

    @MainActor
    @Test func systemSafetyEventsSendLockAndResetPTT() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "valid-gemini-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        for safetyEvent in [SystemSafetyEvent.screenLocked, .systemSleep, .userSessionResigned] {
            model.startSession()
            let session = try #require(engine.snapshotState().sessions.last)
            session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
            await Task.yield()

            hotkey.simulatePress()
            #expect(model.isPTTPressed == true)

            model.handleSystemSafetyEvent(safetyEvent)
            #expect(session.commands().contains(.lock))
            #expect(model.isPTTPressed == false)
            #expect(model.isSessionRunning == false)
            #expect(model.transportState == .disconnected)
        }
    }

    @MainActor
    @Test func blocksSessionStartWithoutAPIKeyOrMicPermission() {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let engine = FakeEngineClient()
        let modelNoKey = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: nil),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        modelNoKey.startSession()
        #expect(modelNoKey.isSessionRunning == false)
        #expect(engine.snapshotState().sessions.isEmpty)
        #expect(modelNoKey.lastErrorMessage != nil)

        let modelNoMic = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "valid-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .denied),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        modelNoMic.startSession()
        #expect(modelNoMic.isSessionRunning == false)
        #expect(engine.snapshotState().sessions.isEmpty)
        #expect(modelNoMic.lastErrorMessage != nil)
    }

    @MainActor
    @Test func setHotkeyBindingWhileHeldReleasesBeforeUnregisteringAndStopsIfUnbound() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "valid-gemini-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        hotkey.simulatePress()
        #expect(model.isPTTPressed == true)
        #expect(session.commands() == [.down])

        var commandsBeforeRegister: [EngineCommand] = []
        var wasPressedBeforeRegister = true
        hotkey.onBeforeRegister = { _ in
            commandsBeforeRegister = session.commands()
            wasPressedBeforeRegister = model.isPTTPressed
        }

        model.setHotkeyBinding(HotkeyBinding(keyCode: 49, carbonModifiers: 0x1000))

        #expect(commandsBeforeRegister == [.down, .up])
        #expect(wasPressedBeforeRegister == false)
        #expect(model.isPTTPressed == false)
        #expect(model.hotkeyBinding == HotkeyBinding(keyCode: 49, carbonModifiers: 0x1000))
        #expect(model.hotkeyRegistered == true)
        #expect(model.isSessionRunning == true)

        hotkey.onBeforeRegister = nil
        hotkey.shouldSucceed = false
        model.setHotkeyBinding(HotkeyBinding(keyCode: 96, carbonModifiers: 0))

        #expect(model.hotkeyRegistered == false)
        #expect(model.canStartSession == false)
        #expect(model.isSessionRunning == false)
        #expect(model.transportState == .disconnected)
        #expect(session.commands().contains(.stop))
        let errorMessage = try #require(model.lastErrorMessage)
        #expect(containsChinese(errorMessage))
        #expect(!errorMessage.contains("hotkey_unbound"))
    }

    @MainActor
    @Test func hotkeyReleaseSendFailureStopsAndFailsClosed() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "valid-gemini-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        model.startSession()
        let session1 = try #require(engine.snapshotState().sessions.last)
        session1.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        hotkey.simulatePress()
        #expect(model.isPTTPressed == true)
        session1.setSendErrorProvider { _ in EngineTransportError.writeFailed("broken_pipe_secret") }

        hotkey.simulateRelease()
        #expect(model.isPTTPressed == false)
        #expect(model.isSessionRunning == false)
        #expect(model.transportState == .disconnected)
        #expect(session1.terminationCount() == 1)
        let err1 = try #require(model.lastErrorMessage)
        #expect(containsChinese(err1))
        #expect(!err1.contains("broken_pipe_secret"))

        model.startSession()
        let session2 = try #require(engine.snapshotState().sessions.last)
        session2.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        hotkey.simulatePress()
        session2.setSendErrorProvider { cmd in
            cmd == .up ? EngineTransportError.writeFailed("up_write_error") : nil
        }

        hotkey.simulateRelease()
        #expect(model.isPTTPressed == false)
        #expect(model.isSessionRunning == false)
        #expect(model.transportState == .disconnected)
        #expect(session2.commands().contains(.lock) || session2.commands().contains(.stop))
        let err2 = try #require(model.lastErrorMessage)
        #expect(containsChinese(err2))
        #expect(!err2.contains("up_write_error"))

        model.startSession()
        let session3 = try #require(engine.snapshotState().sessions.last)
        session3.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        hotkey.simulatePress()
        session3.setSendErrorProvider { _ in EngineTransportError.writeFailed("preset_up_failed") }

        model.setHotkeyBinding(HotkeyBinding(keyCode: 49, carbonModifiers: 0x1000))
        #expect(model.isPTTPressed == false)
        #expect(model.isSessionRunning == false)
        #expect(model.transportState == .disconnected)
        #expect(session3.terminationCount() == 1)
        let err3 = try #require(model.lastErrorMessage)
        #expect(containsChinese(err3))
        #expect(!err3.contains("preset_up_failed"))
    }

    @MainActor
    @Test func blocksSessionStartWhenHotkeyUnboundAndRecoversOnceBound() throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        hotkey.shouldSucceed = false

        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "valid-gemini-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        #expect(model.hotkeyRegistered == false)
        #expect(model.canStartSession == false)

        model.startSession()
        #expect(model.isSessionRunning == false)
        #expect(engine.snapshotState().sessions.isEmpty)
        let blockedMessage = try #require(model.lastErrorMessage)
        #expect(containsChinese(blockedMessage))
        #expect(!blockedMessage.contains("hotkey_unbound"))

        hotkey.shouldSucceed = true
        model.setHotkeyBinding(HotkeyBinding(keyCode: 49, carbonModifiers: 0x1000))
        #expect(model.hotkeyRegistered == true)
        #expect(model.canStartSession == true)

        model.startSession()
        #expect(model.isSessionRunning == true)
        #expect(engine.snapshotState().sessions.count == 1)
    }

    @MainActor
    @Test func closesSessionHandleBeforeDroppingOnHelperFailure() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "valid-gemini-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        model.startSession()
        let idleSession = try #require(engine.snapshotState().sessions.last)
        idleSession.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        idleSession.emit(.message(.failure(code: "audio_error")))
        await Task.yield()

        #expect(model.isSessionRunning == false)
        #expect(model.transportState == .disconnected)
        #expect(idleSession.commands().contains(.stop))
        let audioMsg = try #require(model.lastErrorMessage)
        #expect(containsChinese(audioMsg))
        #expect(!audioMsg.contains("audio_error"))

        model.startSession()
        let heldSession = try #require(engine.snapshotState().sessions.last)
        heldSession.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        hotkey.simulatePress()
        #expect(model.isPTTPressed == true)
        heldSession.emit(.message(.failure(code: "runtime_error")))
        await Task.yield()

        #expect(model.isSessionRunning == false)
        #expect(model.isPTTPressed == false)
        #expect(heldSession.commands().contains(.lock))
        let runtimeMsg = try #require(model.lastErrorMessage)
        #expect(containsChinese(runtimeMsg))
        #expect(!runtimeMsg.contains("runtime_error"))

        model.startSession()
        let brokenSession = try #require(engine.snapshotState().sessions.last)
        brokenSession.setSendErrorProvider { _ in EngineTransportError.writeFailed("stdin_closed") }
        brokenSession.emit(.message(.failure(code: "invalid_config")))
        await Task.yield()

        #expect(model.isSessionRunning == false)
        #expect(brokenSession.terminationCount() == 1)
        let configMsg = try #require(model.lastErrorMessage)
        #expect(containsChinese(configMsg))
        #expect(!configMsg.contains("invalid_config"))
        #expect(!configMsg.contains("stdin_closed"))
    }

    @MainActor
    @Test func preventsTargetLanguageChangeDuringHoldAndExplainsViaChineseBanner() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let settingsStore = UserDefaultsSettingsStore(userDefaults: ephemeral.defaults)
        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        let model = AppModel(
            settingsStore: settingsStore,
            keychainStore: InMemoryKeychainStore(initialKey: "valid-gemini-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        hotkey.simulatePress()
        #expect(model.isPTTPressed == true)

        model.setTargetLanguage("ja")

        #expect(model.targetLanguage == "en")
        #expect(settingsStore.load().targetLanguage == "en")
        #expect(engine.snapshotState().sessions.count == 1)
        #expect(model.isSessionRunning == true)
        #expect(model.isPTTPressed == true)
        let banner = try #require(model.lastErrorMessage)
        #expect(containsChinese(banner))
        #expect(!banner.contains("ja"))

        hotkey.simulateRelease()
        model.setTargetLanguage("ja")

        #expect(model.targetLanguage == "ja")
        #expect(settingsStore.load().targetLanguage == "ja")
        #expect(engine.snapshotState().sessions.count == 2)
        #expect(engine.snapshotState().configs.last?.targetLang == "ja")
        #expect(model.lastErrorMessage == nil)
    }

    @MainActor
    @Test func translatesRustHelperSafeCodesAndNeverExposesRawErrors() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "valid-gemini-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        session.emit(.message(.event(.error(message: "session_error"))))
        await Task.yield()
        let sessionErrMsg = try #require(model.lastErrorMessage)
        #expect(containsChinese(sessionErrMsg))
        #expect(!sessionErrMsg.contains("session_error"))

        session.emit(.message(.event(.connectionStatus(degraded: true, message: "connection_degraded"))))
        await Task.yield()
        let degradedMsg = try #require(model.connectionDegradedMessage)
        #expect(containsChinese(degradedMsg))
        #expect(!degradedMsg.contains("connection_degraded"))

        session.emit(.message(.event(.connectionStatus(degraded: false, message: "reconnected"))))
        await Task.yield()
        #expect(model.connectionDegradedMessage == nil)

        session.emit(.message(.event(.error(message: "wss://api.example.com?key=TOP_SECRET_123 failed"))))
        session.emit(.message(.event(.connectionStatus(degraded: true, message: "HTTP 401 Bearer TOP_SECRET_456"))))
        await Task.yield()

        let rawErrTranslated = try #require(model.lastErrorMessage)
        #expect(containsChinese(rawErrTranslated))
        for forbidden in ["wss://", "TOP_SECRET_123", "api.example.com", "failed"] {
            #expect(!rawErrTranslated.contains(forbidden))
        }

        let rawDegradedTranslated = try #require(model.connectionDegradedMessage)
        #expect(containsChinese(rawDegradedTranslated))
        for forbidden in ["HTTP 401", "Bearer", "TOP_SECRET_456"] {
            #expect(!rawDegradedTranslated.contains(forbidden))
        }

        let unknownFallback = SessionFailureMapper.chineseMessage(forSafeCode: "RAW_UNEXPECTED_TOKEN_XYZ")
        #expect(containsChinese(unknownFallback))
        #expect(!unknownFallback.contains("RAW_UNEXPECTED_TOKEN_XYZ"))

        let helperCodes = [
            "already_running",
            "not_running",
            "invalid_config",
            "runtime_error",
            "audio_error",
            "invalid_command",
            "engine_init_failed",
            "session_error",
            "connection_degraded",
            "hotkey_unbound",
        ]
        for code in helperCodes {
            let translated = SessionFailureMapper.chineseMessage(forSafeCode: code)
            #expect(containsChinese(translated))
            #expect(!translated.contains(code))
            #expect(translated != unknownFallback)
        }
    }

    @MainActor
    @Test func missingPrerequisitesFollowPriorityOrderAndRouteStartWithoutPrompting() {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let engine = FakeEngineClient()
        let mic = FakeMicrophonePermissionProvider(state: .notDetermined)
        let keychain = InMemoryKeychainStore(initialKey: nil)
        let hotkey = FakeHotkeyController()
        hotkey.shouldSucceed = false

        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: keychain,
            microphonePermissionProvider: mic,
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        #expect(model.missingPrerequisites == [.microphonePermission, .apiKey, .hotkey])
        #expect(model.firstMissingPrerequisiteSection == .audio)
        #expect(model.requestStartOrRouteToSetup() == .audio)
        #expect(mic.requestCallCount == 0)
        #expect(engine.snapshotState().sessions.isEmpty)
        #expect(model.isSessionRunning == false)
        #expect(model.lastErrorMessage == nil)

        mic.state = .authorized
        model.refreshPermissionStatus()
        #expect(model.missingPrerequisites == [.apiKey, .hotkey])
        #expect(model.firstMissingPrerequisiteSection == .apiKey)
        #expect(model.requestStartOrRouteToSetup() == .apiKey)
        #expect(engine.snapshotState().sessions.isEmpty)
        #expect(model.isSessionRunning == false)
        #expect(model.lastErrorMessage == nil)

        model.saveAPIKey("valid-key")
        #expect(model.missingPrerequisites == [.hotkey])
        #expect(model.firstMissingPrerequisiteSection == .general)
        #expect(model.requestStartOrRouteToSetup() == .general)
        #expect(engine.snapshotState().sessions.isEmpty)
        #expect(model.isSessionRunning == false)
        #expect(model.lastErrorMessage == nil)

        hotkey.shouldSucceed = true
        #expect(model.requestStartOrRouteToSetup() == nil)
        #expect(model.missingPrerequisites.isEmpty)
        #expect(model.isSessionRunning == true)
        #expect(engine.snapshotState().sessions.count == 1)
    }

    @MainActor
    @Test func needsAudioOutputAdvisoryReflectsVirtualMicAndSpeakerMonitorState() async {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let engine = FakeEngineClient(
            snapshot: FfiDeviceSnapshot(
                platform: .macOs,
                physicalMics: [FfiAudioDevice(uid: "mic-1", name: "Built-in Mic", isDefault: true)],
                virtualMicReady: false,
                defaultMicLoopback: false,
                outputRoute: .builtInSpeaker,
                aecCapability: .macOsVoiceProcessingIo
            )
        )
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "valid-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        #expect(model.needsAudioOutputAdvisory == false)

        await model.refreshDevices()
        #expect(model.needsAudioOutputAdvisory == true)

        model.setMonitorSpeakers(true)
        #expect(model.needsAudioOutputAdvisory == false)

        model.setMonitorSpeakers(false)
        #expect(model.needsAudioOutputAdvisory == true)

        engine.devicesResult = .success(
            FfiDeviceSnapshot(
                platform: .macOs,
                physicalMics: [FfiAudioDevice(uid: "mic-1", name: "Built-in Mic", isDefault: true)],
                virtualMicReady: true,
                defaultMicLoopback: false,
                outputRoute: .headphones,
                aecCapability: .macOsVoiceProcessingIo
            )
        )
        await model.refreshDevices()
        #expect(model.needsAudioOutputAdvisory == false)
    }

    @MainActor
    @Test func audioChangeDuringActiveSessionFlagsRestartAndRestartAppliesNewConfig() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "valid-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        model.setMonitorSpeakers(true)
        #expect(model.needsSessionRestartForAudioChange == false)
        model.setMonitorSpeakers(false)

        model.startSession()
        let firstSession = try #require(engine.snapshotState().sessions.first)
        firstSession.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        #expect(model.needsSessionRestartForAudioChange == false)

        model.setMonitorSpeakers(true)
        #expect(model.needsSessionRestartForAudioChange == true)

        model.setMonitorSpeakers(false)
        #expect(model.needsSessionRestartForAudioChange == false)

        await model.refreshDevices()
        model.selectMicrophone(uid: "mic-2")
        model.setMonitorSpeakers(true)
        #expect(model.needsSessionRestartForAudioChange == true)

        hotkey.simulatePress()
        #expect(model.isPTTPressed == true)
        model.restartSessionIfRunning()
        #expect(engine.snapshotState().sessions.count == 1)
        #expect(model.needsSessionRestartForAudioChange == true)
        let blockedNotice = try #require(model.lastErrorMessage)
        #expect(containsChinese(blockedNotice))

        hotkey.simulateRelease()
        model.restartSessionIfRunning()
        #expect(engine.snapshotState().sessions.count == 2)
        let restartedConfig = try #require(engine.snapshotState().configs.last)
        #expect(restartedConfig.inputDeviceUID == "mic-2")
        #expect(restartedConfig.monitorSpeakers == true)
        #expect(model.needsSessionRestartForAudioChange == false)

        model.setMonitorSpeakers(false)
        #expect(model.needsSessionRestartForAudioChange == true)
        model.stopSession()
        #expect(model.needsSessionRestartForAudioChange == false)
    }

    @MainActor
    @Test func hudPresentationModeFollowsFourStateTransitionsAndSixSecondLinger() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        let lingerScheduler = FakeLingerTimerScheduler()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "valid-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine,
            lingerTimerScheduler: lingerScheduler
        )

        #expect(model.hudPresentationMode == .hidden)
        #expect(model.shouldShowHUD == false)

        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        #expect(model.hudPresentationMode == .compactPill)
        #expect(model.shouldShowHUD == true)

        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()
        #expect(model.hudPresentationMode == .compactPill)

        model.setHideHUDWhenIdle(true)
        #expect(model.hudPresentationMode == .hidden)
        #expect(model.shouldShowHUD == false)

        session.emit(.message(.event(.connectionStatus(degraded: true, message: "connection_degraded"))))
        await Task.yield()
        #expect(model.hudPresentationMode == .compactPill)
        #expect(model.shouldShowHUD == true)

        session.emit(.message(.event(.connectionStatus(degraded: false, message: "ok"))))
        await Task.yield()
        #expect(model.hudPresentationMode == .hidden)

        hotkey.simulatePress()
        session.emit(.message(.event(.stateChanged(state: .translating, stateLabel: "拾音与翻译中", targetLang: "en"))))
        session.emit(.message(.event(.transcriptUpdate(turnGen: 1, isInput: true, text: "你好世界", languageCode: "zh-CN", finished: true))))
        session.emit(.message(.event(.transcriptUpdate(turnGen: 1, isInput: false, text: "Hello world", languageCode: "en", finished: true))))
        await Task.yield()
        #expect(model.hudPresentationMode == .liveCaption)
        #expect(model.isCaptionLingering == true)

        hotkey.simulateRelease()
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()
        #expect(model.hudPresentationMode == .liveCaption)
        #expect(lingerScheduler.scheduledDurations == [6.0])
        #expect(lingerScheduler.hasPendingTimer == true)

        let cancelBeforeNextPress = lingerScheduler.cancelCount
        hotkey.simulatePress()
        #expect(lingerScheduler.cancelCount > cancelBeforeNextPress)
        #expect(lingerScheduler.hasPendingTimer == false)
        #expect(model.hudPresentationMode == .liveCaption)

        hotkey.simulateRelease()
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()
        #expect(lingerScheduler.hasPendingTimer == true)

        lingerScheduler.fire()
        #expect(model.isCaptionLingering == false)
        #expect(model.hudPresentationMode == .hidden)

        model.setHideHUDWhenIdle(false)
        #expect(model.hudPresentationMode == .compactPill)

        session.emit(.message(.event(.transcriptUpdate(turnGen: 2, isInput: false, text: "Second turn", languageCode: "en", finished: true))))
        await Task.yield()
        #expect(model.hudPresentationMode == .liveCaption)
        #expect(lingerScheduler.hasPendingTimer == true)

        lingerScheduler.fire()
        #expect(model.hudPresentationMode == .compactPill)

        hotkey.simulatePress()
        session.emit(.message(.event(.stateChanged(state: .translating, stateLabel: "拾音与翻译中", targetLang: "en"))))
        await Task.yield()
        #expect(model.hudPresentationMode == .liveCaption)

        model.handleSystemSafetyEvent(.screenLocked)
        #expect(model.isCaptionLingering == false)
        #expect(model.hudPresentationMode == .hidden)
        #expect(lingerScheduler.hasPendingTimer == false)
    }

    @MainActor
    @Test func sessionFailureMapperReferencesOnlyNewThreeTabs() {
        let missingKey = SessionFailureMapper.chineseMessage(forSafeCode: "missing_api_key")
        let virtualMic = SessionFailureMapper.chineseMessage(forSafeCode: "virtual_mic_not_ready")
        let audioErr = SessionFailureMapper.chineseMessage(forSafeCode: "audio_error")
        let initErr = SessionFailureMapper.chineseMessage(forSafeCode: "engine_init_failed")
        let hotkeyErr = SessionFailureMapper.chineseMessage(forSafeCode: "hotkey_unbound")

        #expect(missingKey.contains("API 密钥"))
        #expect(virtualMic.contains("音频"))
        #expect(audioErr.contains("音频"))
        #expect(initErr.contains("音频"))
        #expect(hotkeyErr.contains("通用"))

        let allMessages = [missingKey, virtualMic, audioErr, initErr, hotkeyErr]
        for msg in allMessages {
            for removedTab in ["总览", "接口与密钥", "权限与设备", "音频与语言"] {
                #expect(!msg.contains(removedTab))
            }
        }
    }

    @MainActor
    @Test func mainQueueLingerTimerSchedulerFiresOnceAndRespectsCancellation() async throws {
        let scheduler = MainQueueLingerTimerScheduler()

        var fireCount = 0
        scheduler.schedule(after: 0.02) {
            fireCount += 1
        }

        for _ in 0..<50 {
            if fireCount >= 1 {
                break
            }
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        #expect(fireCount == 1)

        try await Task.sleep(nanoseconds: 40_000_000)
        #expect(fireCount == 1)

        var cancelledCount = 0
        scheduler.schedule(after: 0.02) {
            cancelledCount += 1
        }
        scheduler.cancel()
        try await Task.sleep(nanoseconds: 60_000_000)
        #expect(cancelledCount == 0)

        var supersededCount = 0
        var latestCount = 0
        scheduler.schedule(after: 0.05) {
            supersededCount += 1
        }
        scheduler.schedule(after: 0.02) {
            latestCount += 1
        }
        for _ in 0..<50 {
            if latestCount >= 1 {
                break
            }
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        try await Task.sleep(nanoseconds: 60_000_000)
        #expect(supersededCount == 0)
        #expect(latestCount == 1)
    }

    private func containsChinese(_ text: String) -> Bool {
        text.unicodeScalars.contains { scalar in
            (0x4E00 ... 0x9FFF).contains(scalar.value)
        }
    }
}

extension AppModelStateTests {
    @MainActor @Test func recordingSuspendsHeldShortcutAndRestoresItWithoutStoppingSession() throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }
        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "test-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )
        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        hotkey.simulatePress()
        var beforeSuspension: [EngineCommand] = []
        hotkey.onBeforeUnregister = { beforeSuspension = session.commands() }
        model.beginHotkeyRecording()
        hotkey.onBeforeUnregister = nil
        #expect(beforeSuspension == [.down, .up])
        #expect(session.commands() == [.down, .up])
        #expect(model.isSessionRunning && model.hotkeyRegistered)
        #expect(!model.isPTTPressed)
        #expect(hotkey.unregisterCount == 1)
        hotkey.simulatePress()
        #expect(!model.isPTTPressed)
        model.updateRecordingModifierSymbols(["⌃"])
        #expect(model.hotkeyRecordingStatus == .listening(liveModifierSymbols: ["⌃"]))
        model.cancelHotkeyRecording()
        #expect(!model.isRecordingHotkey)
        hotkey.simulatePress()
        #expect(model.isPTTPressed)
        model.beginHotkeyRecording()
        model.handleSystemSafetyEvent(.screenLocked)
        #expect(!model.isRecordingHotkey && !model.isSessionRunning)
        #expect(session.commands().last == .lock)
        model.beginHotkeyRecording()
        let registrations = hotkey.registeredBindings
        model.handleSystemSafetyEvent(.appWillTerminate)
        #expect(hotkey.registeredBindings == registrations)
        #expect(!model.hotkeyRegistered && !model.isRecordingHotkey)
    }

    @MainActor @Test func recordingCommitsOnlyAfterValidationConfirmationAndRegistration() {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }
        let store = UserDefaultsSettingsStore(userDefaults: ephemeral.defaults)
        let hotkey = FakeHotkeyController()
        let checker = FakeHotkeyConflictChecker()
        let model = AppModel(
            settingsStore: store,
            keychainStore: InMemoryKeychainStore(initialKey: "test-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: checker,
            engineClient: FakeEngineClient()
        )
        let candidate = HotkeyBinding(keyCode: 40, carbonModifiers: 0x1200)
        let old = HotkeyBinding.fn
        model.beginHotkeyRecording()
        model.handleRecordedKeyCandidate(.init(keyCode: 56, carbonModifiers: 512))
        #expect(model.hotkeyRecordingStatus == .listening(liveModifierSymbols: []))
        model.handleRecordedKeyCandidate(.init(keyCode: 0, carbonModifiers: 0))
        if case .validationError = model.hotkeyRecordingStatus {} else { Issue.record("Expected validation error") }
        let blocked = HotkeyConflict(kind: .appShortcut(menuTitle: "菜单"), severity: .blocking, message: "冲突")
        checker.conflicts[candidate] = blocked
        model.handleRecordedKeyCandidate(candidate)
        #expect(model.hotkeyRecordingStatus == .blockingConflict(candidate: candidate, conflict: blocked))
        #expect(model.hotkeyBinding == old && store.load().hotkeyBinding == old)
        model.retryHotkeyRecording()
        #expect(model.hotkeyRecordingStatus == .listening(liveModifierSymbols: []))
        let warning = HotkeyConflict(kind: .systemSymbolicHotKey(actionName: nil), severity: .warning, message: "系统")
        checker.conflicts[candidate] = warning
        model.handleRecordedKeyCandidate(candidate)
        #expect(model.hotkeyRecordingStatus == .pendingWarningConfirmation(candidate: candidate, conflict: warning))
        #expect(store.load().hotkeyBinding == old)
        hotkey.shouldSucceed = false
        model.confirmPendingHotkeyWarning()
        #expect(model.hotkeyRecordingStatus == .blockingConflict(candidate: candidate, conflict: .registrationFailed(osStatus: -9878)))
        #expect(model.hotkeyBinding == old && store.load().hotkeyBinding == old)
        hotkey.shouldSucceed = true
        model.cancelHotkeyRecording()
        #expect(model.hotkeyRegistered && model.hotkeyBinding == old)
        model.beginHotkeyRecording()
        model.handleRecordedKeyCandidate(candidate)
        model.confirmPendingHotkeyWarning()
        #expect(model.hotkeyBinding == candidate && store.load().hotkeyBinding == candidate)
        #expect(model.hotkeyConflict == warning && model.canStartSession)
        #expect(!model.isRecordingHotkey)
        model.beginHotkeyRecording()
        hotkey.shouldSucceed = false
        model.handleRecordedKeyCandidate(HotkeyBinding(keyCode: 96, carbonModifiers: 0))
        #expect(model.hotkeyRecordingStatus == .blockingConflict(candidate: HotkeyBinding(keyCode: 96, carbonModifiers: 0), conflict: .registrationFailed(osStatus: -9878)))
        #expect(store.load().hotkeyBinding == candidate)
        hotkey.shouldSucceed = true
        model.cancelHotkeyRecording()
        #expect(model.hotkeyRegistered && model.hotkeyBinding == candidate)
        #expect(hotkey.registeredBindings.last == candidate)
        model.beginHotkeyRecording()
        model.handleRecordedKeyCandidate(HotkeyBinding(keyCode: 96, carbonModifiers: 0))
        #expect(model.hotkeyBinding == HotkeyBinding(keyCode: 96, carbonModifiers: 0) && model.hotkeyConflict == nil)
        #expect(store.load().hotkeyBinding == HotkeyBinding(keyCode: 96, carbonModifiers: 0) && !model.isRecordingHotkey)
        hotkey.shouldSucceed = false
        model.setHotkeyBinding(HotkeyBinding(keyCode: 49, carbonModifiers: 0x1000))
        model.refreshHotkeyConflicts()
        #expect(model.hotkeyConflict?.kind == .registrationFailed(osStatus: -9878))
        #expect(!model.canStartSession)
        hotkey.shouldSucceed = true
        model.recheckAndRebindHotkey()
        #expect(model.canStartSession && model.lastErrorMessage == nil && model.hotkeyConflict == nil)
    }
}

extension AppModelStateTests {
    @MainActor @Test func fnDenialAndRegistrationRacesPreserveF8AndRunningSession() throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }
        let store = UserDefaultsSettingsStore(userDefaults: ephemeral.defaults)
        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        let permission = FakeModifierMonitoringPermissionProvider()
        let checker = FakeHotkeyConflictChecker()
        hotkey.fnPermission = permission
        let model = AppModel(
            settingsStore: store,
            keychainStore: InMemoryKeychainStore(initialKey: "test-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: checker,
            modifierPermissionProvider: permission,
            engineClient: engine
        )
        #expect(!model.hotkeyRegistered && model.hotkeyConflict == .permissionRequired)
        #expect(model.lastErrorMessage == nil && permission.opens == 0)
        model.refreshFnPermission()
        #expect(!model.fnAuthorized)
        let f8 = HotkeyBinding(keyCode: 100, carbonModifiers: 0)
        model.beginHotkeyRecording()
        model.handleRecordedKeyCandidate(f8)
        #expect(model.hotkeyRecordingStatus == .idle && store.load().hotkeyBinding == f8)
        #expect(permission.opens == 0)
        model.startSession()
        defer { model.stopSession() }
        let session = try #require(engine.snapshotState().sessions.first)
        model.openHotkeyPermissionSettings()
        let warning = HotkeyConflict(kind: .fnSystemAction(actionName: "听写"), severity: .warning, message: "听写")
        checker.conflicts[.fn] = warning

        #expect(!model.showFnPermissionAlert)

        func expectF8(alert: Bool) {
            #expect(model.showFnPermissionAlert == alert)
            model.showFnPermissionAlert = false
            #expect(model.hotkeyBinding == f8 && store.load().hotkeyBinding == f8)
            #expect(model.hotkeyRegistered && model.hotkeyRecordingStatus == .idle)
            #expect(model.isSessionRunning && !session.commands().contains(.stop))
            #expect(model.lastErrorMessage == nil && permission.opens == 1)
            hotkey.simulatePress()
            #expect(model.isPTTPressed)
            hotkey.simulateRelease()
        }

        model.beginHotkeyRecording()
        model.handleRecordedKeyCandidate(.fn)
        expectF8(alert: true)
        model.resetHotkeyToDefault()
        expectF8(alert: true)
        model.setHotkeyBinding(.fn)
        expectF8(alert: true)

        permission.authorized = true
        model.refreshFnPermission()
        #expect(model.fnAuthorized)
        expectF8(alert: false)
        model.beginHotkeyRecording()
        model.handleRecordedKeyCandidate(.fn)
        #expect(model.hotkeyRecordingStatus == .pendingWarningConfirmation(candidate: .fn, conflict: warning))
        model.retryHotkeyRecording()
        #expect(model.hotkeyRecordingStatus == .listening(liveModifierSymbols: []))
        #expect(store.load().hotkeyBinding == f8)
        model.handleRecordedKeyCandidate(.fn)
        permission.authorized = false
        model.confirmPendingHotkeyWarning()
        #expect(!model.fnAuthorized)
        expectF8(alert: true)

        hotkey.onBeforeRegister = { if $0.isFnKey { permission.authorized = false } }
        permission.authorized = true
        model.beginHotkeyRecording()
        model.handleRecordedKeyCandidate(.fn)
        model.confirmPendingHotkeyWarning()
        #expect(!permission.authorized && !model.fnAuthorized)
        expectF8(alert: true)

        checker.conflicts.removeAll()
        permission.authorized = true
        model.resetHotkeyToDefault()
        #expect(!permission.authorized && !model.fnAuthorized)
        expectF8(alert: true)
        hotkey.fnPermission = nil
        permission.authorized = true
        model.beginHotkeyRecording()
        model.handleRecordedKeyCandidate(.fn)
        #expect(!permission.authorized && !model.fnAuthorized)
        expectF8(alert: true)
        hotkey.fnPermission = permission
        hotkey.onBeforeRegister = nil
        permission.authorized = true
        checker.conflicts[.fn] = warning
        model.beginHotkeyRecording()
        model.handleRecordedKeyCandidate(.fn)
        model.confirmPendingHotkeyWarning()
        #expect(model.hotkeyBinding == .fn && store.load().hotkeyBinding == .fn)
        #expect(hotkey.registeredBindings.last == .fn && model.hotkeyConflict == warning)
        #expect(model.isSessionRunning && permission.opens == 1)
        model.setHotkeyBinding(f8)
        model.resetHotkeyToDefault()
        #expect(model.hotkeyRecordingStatus == .pendingWarningConfirmation(candidate: .fn, conflict: warning))
        #expect(store.load().hotkeyBinding == f8)
        model.cancelHotkeyRecording()
        expectF8(alert: false)
        checker.conflicts.removeAll()
        model.setHotkeyBinding(f8)
        model.resetHotkeyToDefault()
        #expect(model.hotkeyBinding == .fn && store.load().hotkeyBinding == .fn)
        #expect(hotkey.registeredBindings.last == .fn)
    }
}

@Suite struct DeviceEvents {
    @MainActor
    @Test func interruptionKeepsPhysicalReleaseAndRefreshesDevices() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }
        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        let permission = FakeModifierMonitoringPermissionProvider()
        permission.authorized = true
        hotkey.fnPermission = permission
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "test-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            modifierPermissionProvider: permission,
            engineClient: engine
        )
        await model.refreshDevices()
        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        hotkey.simulatePress()
        #expect(model.isHotkeyHeld && model.isPTTPressed)
        let initialQueries = engine.snapshotState().queryCount
        for code in ["input_lost", "restored"] {
            let json = #"{"DeviceStatusChanged":{"reason":"\#(code)","state":"Ready"}}"#
            let message = try EngineProtocolCodec.decodeLine(Data(json.utf8))
            session.emit(.message(message))
            for _ in 0..<20 { await Task.yield() }
            #expect(model.isHotkeyHeld)
            #expect(!model.isPTTPressed)
            #expect(model.lastNoticeMessage != nil)
            model.setDefaultModel(.liveTranslate)
            model.setTargetLanguage("ja")
            model.selectMicrophone(uid: "mic-2")
            #expect(model.defaultModel == .livePrompt)
            #expect(model.targetLanguage == "en")
            #expect(model.selectedInputDeviceName == "USB Studio Mic")
            let saved = UserDefaultsSettingsStore(userDefaults: ephemeral.defaults).load()
            #expect(saved.selectedInputDeviceName == "USB Studio Mic")
            #expect(model.needsSessionRestartForAudioChange)
            model.restartSessionIfRunning()
            let current = engine.snapshotState()
            #expect(current.configs.count == 1)
            #expect(current.configs.first?.inputDeviceUID == nil)
            #expect(current.sessions.count == 1)
            #expect(current.sessions.first === session)
            hotkey.simulatePress()
            #expect(session.commands() == [.down])
        }
        #expect(engine.snapshotState().queryCount > initialQueries)
        hotkey.simulateRelease()
        hotkey.simulatePress()
        #expect(session.commands() == [.down, .up, .down])
        #expect(model.isPTTPressed)
        hotkey.simulateRelease()
        let beforeLoss = session.commands()
        #expect(beforeLoss == [.down, .up, .down, .up])
        session.emit(.message(.event(.deviceStatusChanged(reason: .inputLost, state: .ready))))
        for _ in 0..<20 { await Task.yield() }
        hotkey.simulatePress()
        #expect(model.isHotkeyHeld)
        #expect(!model.isPTTPressed)
        model.setTargetLanguage("ja")
        #expect(model.targetLanguage == "en")
        #expect(session.commands() == beforeLoss)
        session.emit(.message(.event(.deviceStatusChanged(reason: .restored, state: .ready))))
        for _ in 0..<20 { await Task.yield() }
        hotkey.simulatePress()
        #expect(!model.isPTTPressed)
        #expect(session.commands() == beforeLoss)
        hotkey.simulateRelease()
        #expect(session.commands() == beforeLoss)
        hotkey.simulatePress()
        #expect(model.isPTTPressed)
        #expect(session.commands() == beforeLoss + [.down])
        model.stopSession()
    }

    @MainActor
    @Test func deviceFeedbackSurvivesImmediateRecoveryUntilFreshPress() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }
        let engine = FakeEngineClient()
        let hotkey = FakeHotkeyController()
        let permission = FakeModifierMonitoringPermissionProvider()
        permission.authorized = true
        hotkey.fnPermission = permission
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "test-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            modifierPermissionProvider: permission,
            engineClient: engine
        )
        model.setHideHUDWhenIdle(true)
        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        let pill = HUDCompactPillView(model: model)
        let banner = InlineAlertBannerView(model: model)
        func signal(_ reason: DeviceReason) {
            session.emit(.message(.event(.deviceStatusChanged(reason: reason, state: .ready))))
        }
        for (reason, cause) in [(DeviceReason.inputLost, "输入"), (.writerLost, "虚拟麦克风"), (.loopback, "回环")] {
            signal(reason)
            for _ in 0..<20 { await Task.yield() }
            let menu = MenuBarPresentation(model: model)
            #expect(menu.statusHeaderTitle.contains(cause))
            #expect(menu.statusToolTip.contains("静音"))
            #expect(menu.statusSymbolName == "mic.slash.fill")
            #expect(model.hudPresentationMode == .compactPill)
            #expect(pill.compactTitle.contains(cause))
            #expect(!pill.compactTitle.contains("按住"))
            #expect(banner.activeBanner?.icon == "exclamationmark.triangle.fill")
            #expect(banner.activeBanner?.dismissible == false)
        }
        signal(.restored)
        for _ in 0..<20 { await Task.yield() }
        #expect(pill.compactTitle.contains("回环"))
        #expect(pill.compactTitle.contains("已恢复"))
        #expect(!pill.compactTitle.contains("松开"))
        hotkey.simulatePress()
        #expect(!pill.compactTitle.contains("已恢复"))
        signal(.defaultChanged)
        signal(.restored)
        for _ in 0..<20 { await Task.yield() }
        #expect(model.hudPresentationMode == .compactPill)
        #expect(pill.compactTitle.contains("默认输入"))
        #expect(pill.compactTitle.contains("已恢复"))
        #expect(pill.compactTitle.contains("松开"))
        #expect(MenuBarPresentation(model: model).statusToolTip.contains(pill.compactTitle))
        #expect(banner.activeBanner?.text == pill.compactTitle)
        hotkey.simulateRelease()
        #expect(!pill.compactTitle.contains("松开"))
        hotkey.simulatePress()
        #expect(model.hudPresentationMode == .liveCaption)
        #expect(banner.activeBanner == nil)
        session.emit(.message(.event(.connectionStatus(degraded: true, message: "connection_degraded"))))
        session.emit(.message(.event(.error(message: "audio_error"))))
        for _ in 0..<20 { await Task.yield() }
        let error = try #require(model.lastErrorMessage)
        signal(.inputLost)
        for _ in 0..<20 { await Task.yield() }
        #expect(model.lastErrorMessage == error)
        #expect(model.connectionDegradedMessage != nil)
        #expect(banner.activeBanner?.text == error)
        #expect(pill.compactTitle.contains("静音"))
        model.clearBannerMessages()
        #expect(banner.activeBanner?.icon == "wifi.exclamationmark")
        model.stopSession()
        #expect(model.hudPresentationMode == .hidden)
        #expect(banner.activeBanner == nil)
        #expect(!MenuBarPresentation(model: model).statusToolTip.contains("输入"))
    }
}
