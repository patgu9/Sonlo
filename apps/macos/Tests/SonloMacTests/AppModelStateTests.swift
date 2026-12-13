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
            engineClient: engine
        )

        #expect(mic.requestCallCount == 0)
        #expect(engine.snapshotState().configs.isEmpty)
        #expect(model.isSessionRunning == false)
        #expect(model.transportState == .disconnected)
        #expect(model.statusLabel == TransportState.disconnected.canonicalLabel)
        #expect(model.shouldShowHUD == false)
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

        // Hold hotkey -> down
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

        // Stale older turn_gen update must be ignored
        session.emit(.message(.event(.transcriptUpdate(turnGen: 1, isInput: false, text: "Stale text", languageCode: "en", finished: true))))
        await Task.yield()
        #expect(model.transcript.outputText == "Hello everyone")

        // Release hotkey -> up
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
            engineClient: engine
        )

        // Session 1 encounters helper failure while PTT is held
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

        // Recovery: start Session 2 cleanly
        model.startSession()
        let sessions = engine.snapshotState().sessions
        #expect(sessions.count == 2)
        let secondSession = try #require(sessions.last)
        secondSession.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        #expect(model.isSessionRunning == true)
        #expect(model.transportState == .ready)
        #expect(model.lastErrorMessage == nil)

        // Late/stale events from Session 1 must NOT corrupt Session 2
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
            engineClient: engine
        )

        modelNoMic.startSession()
        #expect(modelNoMic.isSessionRunning == false)
        #expect(engine.snapshotState().sessions.isEmpty)
        #expect(modelNoMic.lastErrorMessage != nil)
    }
}
