import CoreAudio
import Foundation
import Testing
@testable import SonloMacCore

@MainActor
private final class PreviewOutput: AudioOutputRouteChecking, AudioSamplePlaying {
    var playing = false
    func verifiedPhysicalOutputDevice() -> AudioOutputDeviceInfo? {
        .init(deviceID: 1, uid: "usb", name: "Headphones", transportType: kAudioDeviceTransportTypeUSB)
    }
    func observe(_ handler: @escaping @MainActor @Sendable () -> Void) throws -> () -> Void { {} }
    func play(_ data: Data, deviceID: UInt32, completion: @escaping @MainActor @Sendable () -> Void) throws {
        playing = true
    }
    func stop() { playing = false }
}

@MainActor
private final class RecordingCapture: PersonalVoiceAudioCapturing {
    var isRecording = false
    var duration: Double { 1 }
    func start(at url: URL) throws {
        try Data([1]).write(to: url)
        isRecording = true
    }
    func stop() { isRecording = false }
}

@MainActor
struct PersonalVoiceTests {
    let defaults = EphemeralUserDefaults()
    let engine = FakeEngineClient()
    let timer = FakeLingerTimerScheduler()
    let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    let id = FakePersonalVoices.profile.id
    var store: UserDefaultsSettingsStore { UserDefaultsSettingsStore(userDefaults: defaults.defaults) }

    func makeModel(offline: Bool = false, keyed: Bool = true) -> AppModel {
        let keys = FixtureProfileKeys(available: keyed)
        return AppModel(settingsStore: store, keychainStore: InMemoryKeychainStore(initialKey: offline ? nil : "fixture"),
                        microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
                        hotkeyController: FakeHotkeyController(), hotkeyConflictChecker: FakeHotkeyConflictChecker(),
                        engineClient: engine, recoveryTimerScheduler: timer, profileKeyStore: keys,
                        personalVoiceClient: PersonalVoiceClient(engine: engine, keys: keys, profileRoot: root))
    }

    func emit(_ event: FfiAppEvent) async throws {
        let session = try #require(engine.snapshotState().sessions.last)
        session.emit(.message(.event(event)))
        await withCheckedContinuation { continuation in DispatchQueue.main.async { continuation.resume() } }
    }

    @Test func offlineManagementKeepsCloudSetupAndDeletesRecording() async throws {
        defer { defaults.cleanup(); try? FileManager.default.removeItem(at: root) }
        let model = makeModel(offline: true)
        model.selectedSection = .voice
        model.voicePage.setWindowVisible(true, model: model)
        for _ in 0..<100 where model.personalVoice.runtime == nil { try await Task.sleep(for: .milliseconds(2)) }
        #expect(model.personalVoice.runtime?.ready == true)
        #expect(model.voicePage.state == .needsSetup)
        let kore = try #require(GeminiVoice("Kore"))
        model.setVoice(kore)
        let denied = await model.extractRecordedPersonalVoice(taskID: "denied", consentConfirmed: false)
        #expect(!denied)
        #expect(model.lastErrorMessage == SessionFailureMapper.chineseMessage(forSafeCode: "consent_required"))
        let recording = try ManagedRecording(root: root, id: "record")
        try Data([1]).write(to: recording.file)
        let ok = await model.extractRecordedPersonalVoice(taskID: "record", consentConfirmed: true)
        #expect(ok)
        #expect(!FileManager.default.fileExists(atPath: recording.file.path))
        #expect(model.personalVoice.profiles == [FakePersonalVoices.profile])
        #expect(store.load().selectedVoiceSource == .personal(profileID: id, version: 1))
        #expect(model.selectedGeminiVoiceForCheckmark == nil)
        await model.deletePersonalVoice(profileID: id)
        #expect(model.personalVoice.profiles.isEmpty)
        #expect(store.load().selectedVoiceSource == .defaultVoice)
        #expect(store.load().personalVoiceProfileID == nil)
        #expect(model.geminiVoice == kore)
        #expect(model.voicePage.state == .needsSetup)
    }

    @Test func personalLaunchPreservesKoreAndDefersIdleChanges() async throws {
        defer { defaults.cleanup() }
        let model = makeModel()
        let kore = try #require(GeminiVoice("Kore"))
        model.setModelEnabled(.liveTranslate, enabled: true)
        model.setDefaultModel(.liveTranslate)
        model.setBackupModel(.livePrompt)
        model.setVoice(kore)
        model.selectPersonalVoice(profileID: id, version: 1)
        #expect(model.geminiVoice == kore)
        model.startSession()
        let config = try #require(engine.snapshotState().configs.first)
        #expect(config.pipeline == .livePrompt && config.voice == nil && config.backupPipeline == nil)
        #expect(config.personalVoice?.profileID == id && config.personalVoice?.stepMs == 160)
        #expect(timer.scheduledDurations == [35])
        try await emit(.sessionReady(targetLang: "en", route: "", aecStatus: "", confirmed:
            .init(pipeline: .livePrompt, modelID: "live", inputDevice: nil, monitorSpeakers: false,
                  voice: nil, personalVoiceID: id, personalVoiceStepMs: 160)))
        #expect(model.personalVoice.status == .ready(profileID: id, stepMs: 160))
        #expect(MenuBarPresentation.make(from: model).configurationHeaderTitle.contains("我的音色"))
        model.handleHotkeyPressed()
        model.setVoice(kore)
        model.setPersonalVoiceTier(.steady200)
        #expect(model.selectedVoiceSource == .personal(profileID: id, version: 1))
        #expect(model.personalVoiceTier == .lowLatency160)
        model.handleHotkeyReleased()
        model.setVoice(kore)
        #expect(model.needsSessionRestart && model.isSessionRunning)
        #expect(store.load().selectedVoiceSource == .gemini(kore))
        #expect(engine.snapshotState().sessions.count == 1)
        model.restartSessionIfRunning()
        #expect(engine.snapshotState().configs.last?.voice == kore)
        #expect(engine.snapshotState().configs.last?.personalVoice == nil)
        model.handleHotkeyPressed()
        model.selectPersonalVoice(profileID: id, version: 1)
        #expect(model.selectedVoiceSource == .gemini(kore))
        model.handleHotkeyReleased()
        model.selectPersonalVoice(profileID: id, version: 1)
        #expect(model.needsSessionRestart && model.isSessionRunning)
        #expect(makeModel().selectedVoiceSource == .personal(profileID: id, version: 1))
    }

    @Test(arguments: [false, true])
    func preparingBlocksSpeechAndManagementUntilStopped(_ lock: Bool) async throws {
        defer { defaults.cleanup() }
        let model = makeModel()
        model.selectPersonalVoice(profileID: id, version: 1)
        model.startSession()
        try await emit(.preparingVoice(stepMs: 160))
        #expect(model.isPreparingVoice && model.statusLabel == "正在准备个人音色…")
        model.handleHotkeyPressed()
        model.handleHotkeyReleased()
        let ok = await model.extractRecordedPersonalVoice(taskID: "blocked", consentConfirmed: true)
        #expect(!ok)
        model.togglePersonalVoicePreview(.original(.en))
        #expect(model.personalVoice.preview == nil)
        await model.deletePersonalVoice(profileID: id)
        #expect(model.lastErrorMessage == SessionFailureMapper.chineseMessage(forSafeCode: "session_active"))
        #expect(model.personalVoiceProfileID == id)
        if lock { model.handleSystemSafetyEvent(.screenLocked) } else { model.stopSession() }
        #expect(!model.isPreparingVoice && !model.isSessionRunning && !timer.hasPendingTimer)
        #expect(engine.snapshotState().sessions.first?.commands() == [lock ? .lock : .stop])
    }

    @Test func runtimeRetryOverloadAndFallbackPreserveProfileAndPreset() async throws {
        defer { defaults.cleanup() }
        let model = makeModel()
        _ = await engine.voices.extract("fixture")
        model.setVoice(GeminiVoice("Kore"))
        model.selectPersonalVoice(profileID: id, version: 1)
        await engine.voices.setReady(false)
        await model.refreshPersonalVoice()
        guard case .fault(let missing) = model.personalVoice.status else { Issue.record("Missing runtime"); return }
        let runtime = await engine.voices.runtime
        #expect(missing.kind == .runtimeMissing(expectedDir: runtime.expectedDir))
        #expect(missing.offersRetry && missing.offersDefaultVoiceFallback)
        await engine.voices.setReady(true)
        await model.retryPersonalVoice(missing)
        #expect(model.personalVoice.status == .selected)
        model.startSession()
        try await emit(.voicePreparationFailed(code: "timeout", message: "opaque"))
        #expect(!model.isSessionRunning && !timer.hasPendingTimer)
        #expect(model.lastErrorMessage == SessionFailureMapper.chineseMessage(forSafeCode: "timeout"))
        model.startSession()
        try await emit(.voiceTurnFaulted(turnGen: 1, reason: "sustained_overload", activeTier: 160, recommendedTier: 200))
        guard case .fault(let fault) = model.personalVoice.status else { Issue.record("Missing overload"); return }
        #expect(fault.offersSteadyTierSwitch && model.isSessionRunning)
        model.switchToSteadyTierAndRecover()
        #expect(store.load().personalVoiceTier == .steady200 && model.needsSessionRestart)
        #expect(model.lastErrorMessage == nil)
        model.fallbackToDefaultVoice()
        #expect(model.selectedVoiceSource == .defaultVoice && model.geminiVoice == GeminiVoice("Kore"))
        model.restartSessionIfRunning()
        #expect(engine.snapshotState().configs.last?.voice == nil)
    }

    @Test func liveProfileRemainsProtectedAfterIdleSelectionChange() async throws {
        defer { defaults.cleanup() }
        let model = makeModel()
        _ = await engine.voices.extract("fixture")
        model.selectPersonalVoice(profileID: id, version: 1)
        model.startSession()
        try await emit(.preparingVoice(stepMs: 160))
        model.handleHotkeyPressed()
        try await emit(.sessionReady(targetLang: "en", route: "", aecStatus: "", confirmed:
            .init(pipeline: .livePrompt, modelID: "live", inputDevice: nil, monitorSpeakers: false,
                  voice: nil, personalVoiceID: id, personalVoiceStepMs: 160)))
        model.handleHotkeyPressed()
        model.handleHotkeyReleased()
        #expect(engine.snapshotState().sessions.first?.commands().isEmpty == true)
        model.selectPersonalVoice(profileID: String(repeating: "b", count: 32), version: 1)
        await model.deletePersonalVoice(profileID: id)
        let profiles = await engine.voices.profiles
        #expect(profiles == [FakePersonalVoices.profile])
        #expect(model.isSessionRunning && model.needsSessionRestart)
        try await emit(.voiceWorkerFailed(code: "exited", message: "opaque"))
        #expect(model.lastErrorMessage == SessionFailureMapper.chineseMessage(forSafeCode: "worker_failed"))
        model.stopSession()
        guard case .fault(let fault) = model.personalVoice.status else { Issue.record("Lost worker fault"); return }
        #expect(fault.kind == .workerFailed)
    }

    @Test func meetingPresetOverridesOnlyTheNextPersonalLaunch() throws {
        defer { defaults.cleanup() }
        let model = makeModel()
        model.selectPersonalVoice(profileID: id, version: 1)
        let voice = try #require(GeminiVoice("Kore"))
        #expect(model.saveMeetingPreference(bundleID: "org.call", language: "ja", voice: voice))
        model.selectMeetingApps(["org.call"])
        model.startSession()
        let config = try #require(engine.snapshotState().configs.last)
        #expect(config.voice == voice && config.personalVoice == nil)
        model.stopSession()
        model.startSession()
        #expect(engine.snapshotState().configs.last?.personalVoice?.profileID == id)
        timer.fire()
        #expect(!model.isSessionRunning && !timer.hasPendingTimer)
        #expect(model.lastErrorMessage == SessionFailureMapper.chineseMessage(forSafeCode: "timeout"))
    }

    @Test func missingProfileRevertsWithoutReactivatingSavedGeminiVoice() async {
        defer { defaults.cleanup() }
        let model = makeModel()
        model.setVoice(GeminiVoice("Kore"))
        model.selectPersonalVoice(profileID: id, version: 1)
        await model.refreshPersonalVoice()
        let restored = makeModel()
        #expect(restored.selectedVoiceSource == .defaultVoice && restored.personalVoiceProfileID == nil)
        #expect(restored.geminiVoice == GeminiVoice("Kore") && restored.selectedGeminiVoiceForCheckmark == nil)
        #expect(String(reflecting: restored) == "AppModel(<redacted>)")
    }

    @Test func missingKeyStopsBeforeLaunch() {
        defer { defaults.cleanup() }
        let model = makeModel(keyed: false)
        model.selectPersonalVoice(profileID: id, version: 1)
        model.startSession()
        #expect(engine.snapshotState().configs.isEmpty)
        #expect(model.lastErrorMessage == SessionFailureMapper.chineseMessage(forSafeCode: "invalid_key"))
    }

    @Test func safetyEventCancelsCaptureAndRemovesRawAudio() throws {
        defer { defaults.cleanup(); try? FileManager.default.removeItem(at: root) }
        let capture = RecordingCapture()
        let recorder = PersonalVoiceRecorder(profileRoot: root, capture: capture)
        let model = AppModel(settingsStore: store, keychainStore: InMemoryKeychainStore(),
                             hotkeyController: FakeHotkeyController(), engineClient: engine,
                             personalVoiceRecorder: recorder)
        try recorder.start(taskID: "test", consentConfirmed: true)
        let file = root.appendingPathComponent("tasks/test/recording.wav")
        #expect(FileManager.default.fileExists(atPath: file.path))
        model.handleSystemSafetyEvent(.screenLocked)
        #expect(!capture.isRecording && !recorder.isRecording)
        #expect(!FileManager.default.fileExists(atPath: file.path))
    }

    @Test func previewStopsOnEveryBoundary() {
        defer { defaults.cleanup() }
        let model = makeModel()
        let output = PreviewOutput()
        model.personalVoicePlayer = PhysicalPreviewPlayer(routeChecker: output, player: output)
        model.voicePage = VoicePageState(catalog: GeminiVoiceCatalog { _ in Data("{}".utf8) })
        for action in 0..<5 {
            model.selectedSection = .voice
            model.voicePage.setWindowVisible(true, model: model)
            model.togglePersonalVoicePreview(.original(.zh))
            #expect(output.playing)
            switch action {
            case 0: model.handleHotkeyPressed(); model.handleHotkeyReleased()
            case 1: model.selectedSection = .audio
            case 2: model.voicePage.setWindowVisible(false, model: model)
            case 3: model.startSession()
            default: model.handleSystemSafetyEvent(.screenLocked)
            }
            #expect(!output.playing && model.personalVoice.preview == nil)
            model.stopSession()
        }
    }
}
