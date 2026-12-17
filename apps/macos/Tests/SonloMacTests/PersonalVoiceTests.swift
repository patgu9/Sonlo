import CoreAudio
import Foundation
import Testing
@testable import SonloMacCore

@MainActor
final class PreviewOutput: AudioOutputRouteChecking, AudioSamplePlaying {
    var playing = false
    private(set) var playCount = 0
    func verifiedPhysicalOutputDevice() -> AudioOutputDeviceInfo? {
        .init(deviceID: 1, uid: "usb", name: "Headphones", transportType: kAudioDeviceTransportTypeUSB)
    }
    func observe(_ handler: @escaping @MainActor @Sendable () -> Void) throws -> () -> Void { {} }
    func play(_ data: Data, deviceID: UInt32, completion: @escaping @MainActor @Sendable () -> Void) throws {
        playCount += 1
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
        await model.refreshProfiles()
        #expect(model.personalVoice.runtime == nil)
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
        #expect(store.load().selectedVoiceSource == .gemini(kore))
        #expect(model.selectedGeminiVoiceForCheckmark == kore)
        model.cancelPersonalVoiceRecording()
        let target = try #require(model.personalVoice.snapshot?.rows.first)
        model.editVoice(target, as: .delete)
        await model.finishComparison(.saveOnly)
        #expect(model.personalVoice.profiles.isEmpty)
        #expect(store.load().selectedVoiceSource == .gemini(kore))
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
        _ = await engine.voices.extract("fixture")
        await model.refreshProfiles()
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
        #expect(model.deletionBlocked(id))
        model.editVoice(NamedVoice(summary: FakePersonalVoices.profile, name: "会议"), as: .delete)
        #expect(model.personalVoice.draft == nil)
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
        await model.perform(.recheck)
        guard let missing = model.personalVoice.runtimeFault else { Issue.record("Missing runtime"); return }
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
        #expect(model.nextVoiceTitle.contains("200"))
        #expect(store.load().personalVoiceTier == .steady200 && model.needsSessionRestart)
        #expect(model.lastErrorMessage == nil)
        model.fallbackToDefaultVoice()
        #expect(model.selectedVoiceSource == .defaultVoice && model.geminiVoice == GeminiVoice("Kore"))
        model.restartSessionIfRunning()
        #expect(engine.snapshotState().configs.last?.voice == nil)
    }

    @Test func session_steadyOverload_limitsRecoveryToSplitRetryOrDefault() async throws {
        defer { defaults.cleanup() }
        let model = makeModel()
        _ = await engine.voices.extract("fixture")
        await model.refreshProfiles()
        model.setVoice(GeminiVoice("Kore"))
        model.selectPersonalVoice(profileID: id, version: 1)
        model.setPersonalVoiceTier(.steady200)
        model.startSession()
        try await emit(.sessionReady(targetLang: "en", route: "", aecStatus: "", confirmed:
            .init(pipeline: .livePrompt, modelID: "live", inputDevice: nil, monitorSpeakers: false,
                  voice: nil, personalVoiceID: id, personalVoiceStepMs: 200)))
        let before = engine.snapshotState()
        let session = try #require(before.sessions.last)
        let commands = session.commands()

        try await emit(.voiceTurnFaulted(turnGen: 1, reason: "sustained_overload", activeTier: 200, recommendedTier: nil))

        let fault = try #require(model.activePersonalVoiceSessionFault)
        #expect(fault.kind == .turnOverload(activeTier: .steady200, recommendedTier: nil))
        #expect(fault.message == "这句话的音色转换过载，请分段重说或改用默认音色。")
        #expect(model.lastErrorMessage == fault.message)
        #expect(!fault.offersSteadyTierSwitch && fault.offersDefaultVoiceFallback)
        #expect(model.isSessionRunning && model.currentVoiceTitle?.contains("200") == true)
        #expect(engine.snapshotState().configs == before.configs && session.commands() == commands)
        #expect(model.selectedVoiceSource == .personal(profileID: id, version: 1))
        #expect(model.geminiVoice == GeminiVoice("Kore"))
        let saved = store.load()
        #expect(saved.selectedVoiceSource == model.selectedVoiceSource && saved.personalVoiceTier == .steady200)
    }

    @Test func liveProfileRemainsProtectedAfterIdleSelectionChange() async throws {
        defer { defaults.cleanup() }
        let model = makeModel()
        _ = await engine.voices.extract("fixture")
        await model.refreshProfiles()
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
        #expect(model.deletionBlocked(id))
        model.editVoice(NamedVoice(summary: FakePersonalVoices.profile, name: "会议"), as: .delete)
        #expect(model.personalVoice.draft == nil)
        let current = model.currentVoiceTitle
        let next = NamedVoice(summary: .init(id: String(repeating: "b", count: 32), formatVersion: 1,
                                           createdAtUnix: 2), name: "下次会议")
        let catalog = try #require(model.personalVoice.snapshot)
        model.personalVoice.snapshot = .init(revision: catalog.revision, rows: catalog.rows + [next], canCreateKey: false)
        model.editVoice(next, as: .delete)
        try #require(model.personalVoice.draft?.target == next)
        model.cancelPersonalVoiceRecording()
        #expect(model.currentVoiceTitle == current && model.deletionBlocked(id))
        #expect(model.selectedVoiceSource == .personal(profileID: next.id, version: 1))
        #expect(engine.snapshotState().sessions.count == 1)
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
        #expect(model.nextVoiceTitle.contains("Kore"))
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
        await model.refreshProfiles()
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

extension PersonalVoiceTests {
    /// [TC-MAC-721]
    @Test(arguments: [SaveChoice.saveOnly, .use])
    func comparison_explicitChoice_persistsOnlyIdentity(_ choice: SaveChoice) async throws {
        defer { defaults.cleanup(); try? FileManager.default.removeItem(at: root) }
        let model = makeModel(offline: true)
        let kore = try #require(GeminiVoice("Kore"))
        model.setVoice(kore)
        await model.refreshProfiles()
        #expect(await engine.voices.checks == 0)
        await engine.voices.setReady(false)
        await model.perform(.record)
        #expect(model.personalVoice.step == nil && model.personalVoice.runtimeFault != nil)
        await engine.voices.setReady(true)
        await model.perform(.record)
        guard case .consent = model.personalVoice.step else { Issue.record("Missing consent"); return }
        let file = try ManagedRecording(root: root, id: "record")
        try Data([1]).write(to: file.file)
        let extracted = await model.extractRecordedPersonalVoice(taskID: "record", consentConfirmed: true)
        #expect(extracted && model.selectedVoiceSource == .gemini(kore))
        #expect(model.personalVoice.draft?.target.id == id)
        model.personalVoice.draft?.input = "   "
        #expect(model.nameError != nil)
        model.personalVoice.draft?.input = "  客户演示  "
        model.personalVoice.draft?.sample = .ja
        await model.finishComparison(choice)
        #expect(model.personalVoice.step == nil)
        #expect(model.personalVoice.snapshot?.rows.first?.name == "客户演示")
        #expect(!String(describing: defaults.defaults.dictionaryRepresentation()).contains("客户演示"))
        #expect(store.load().selectedVoiceSource == (choice == .use ? .personal(profileID: id, version: 1) : .gemini(kore)))
        let target = try #require(model.personalVoice.snapshot?.rows.first)
        await model.perform(.compare(target))
        #expect(model.personalVoice.draft?.target.id == id)
        model.cancelPersonalVoiceRecording()
        #expect(model.personalVoice.draft == nil)
        model.editVoice(target, as: .rename)
        model.personalVoice.draft?.input = "草稿"
        await engine.voices.externalRename()
        await model.finishComparison(.saveOnly)
        #expect(model.personalVoice.draft?.input == "草稿" && model.personalVoice.editorError != nil)
        #expect(model.personalVoice.snapshot?.rows.first?.name == "外部修改")
        await model.finishComparison(.saveOnly)
        #expect(model.personalVoice.snapshot?.rows.first?.name == "草稿")
    }

    /// [TC-MAC-722]
    @Test func selection_heldBeforeLaunch_preventsDeferredChanges() async throws {
        defer { defaults.cleanup() }
        let model = makeModel(offline: true)
        _ = await engine.voices.extract("fixture")
        await model.refreshProfiles()
        let voice = try #require(model.personalVoice.snapshot?.rows.first)
        model.handleHotkeyPressed()
        #expect(model.voiceChangesBlocked)
        await model.perform(.use(voice))
        model.handleHotkeyReleased()
        #expect(model.selectedVoiceSource == .defaultVoice)
        await model.perform(.use(voice))
        #expect(model.nextVoiceTitle.contains(voice.name))
        model.editVoice(voice, as: .delete)
        model.cancelPersonalVoiceRecording()
        #expect(model.personalVoiceProfileID == id)
        model.editVoice(voice, as: .delete)
        await model.finishComparison(.saveOnly)
        #expect(model.selectedVoiceSource == .defaultVoice)
    }
}

extension PersonalVoiceTests {
    /// [TC-MAC-726]
    @Test func session_rename_refreshesActualAndRedactsPresentation() async throws {
        defer { defaults.cleanup() }
        let model = makeModel()
        _ = await engine.voices.extract("fixture")
        await model.refreshProfiles()
        let row = try #require(model.personalVoice.snapshot?.rows.first)
        await model.perform(.use(row))
        model.startSession()
        try await emit(.sessionReady(targetLang: "en", route: "", aecStatus: "", confirmed:
            .init(pipeline: .livePrompt, modelID: "live", inputDevice: nil, monitorSpeakers: false,
                  voice: nil, personalVoiceID: id, personalVoiceStepMs: 160)))
        model.setPersonalVoiceTier(.steady200)
        model.editVoice(row, as: .rename)
        model.personalVoice.draft?.input = "隐私名称"
        await model.finishComparison(.saveOnly)
        #expect(model.currentVoiceTitle?.contains("160") == true && model.nextVoiceTitle.contains("200"))
        let menu = MenuBarPresentation.make(from: model)
        #expect(menu.configurationHeaderTitle.contains("隐私名称"))
        #expect(menu.configurationHeaderTitle.contains("160 ms"))
        #expect(!String(reflecting: menu).contains("隐私名称"))
        #expect(engine.snapshotState().configs.count == 1)
        #expect(model.deletionBlocked(id))
    }
}

extension PersonalVoiceTests {
    /// [TC-MAC-727]
    @Test(arguments: [0, 1, 2, 3])
    func runtimeCheck_interrupted_neverReopens(_ boundary: Int) async {
        defer { defaults.cleanup() }
        let model = makeModel(offline: true)
        model.selectedSection = .voice
        model.voicePage.setWindowVisible(true, model: model)
        await engine.voices.holdCheck()
        let task = Task { await model.perform(.record) }
        for _ in 0..<1000 {
            if await engine.voices.checking { break }
            await Task.yield()
        }
        #expect(await engine.voices.checking)
        switch boundary {
        case 0: model.handleHotkeyPressed(); model.handleHotkeyReleased()
        case 1: model.voicePage.setWindowVisible(false, model: model)
        case 2: model.handleSystemSafetyEvent(.screenLocked)
        default: model.stopSession()
        }
        await engine.voices.releaseCheck()
        await task.value
        #expect(model.personalVoice.step == nil)
    }

    /// [TC-MAC-728]
    @Test func extraction_unreadableReceipt_retriesCatalogOnly() async throws {
        defer { defaults.cleanup(); try? FileManager.default.removeItem(at: root) }
        let model = makeModel(offline: true)
        model.setVoice(GeminiVoice("Kore"))
        await model.perform(.record)
        let recording = try ManagedRecording(root: root, id: "extract")
        try Data([1]).write(to: recording.file)
        await engine.voices.enqueue([.init(revision: "invalid", rows: [], next_cursor: nil, can_create_key: nil)])
        let success = await model.extractRecordedPersonalVoice(taskID: "extract", consentConfirmed: true)
        #expect(!success && model.personalVoice.catalogError != nil)
        #expect(!FileManager.default.fileExists(atPath: recording.file.path))
        await model.refreshProfiles()
        #expect(model.personalVoice.draft?.target.id == id)
        model.personalVoice.draft?.input = "未提交"
        model.cancelPersonalVoiceRecording()
        #expect(model.personalVoice.snapshot?.rows.first?.name == "我的音色 1")
        #expect(model.selectedGeminiVoiceForCheckmark?.name == "Kore")
    }

    /// [TC-MAC-729]
    @Test func comparison_twoProfiles_rejectsWrongTargetAndDuplicate() async throws {
        defer { defaults.cleanup() }
        let model = makeModel(offline: true)
        let first = NamedVoice(summary: FakePersonalVoices.profile, name: "日常聊天")
        let second = NamedVoice(summary: .init(id: String(repeating: "b", count: 32), formatVersion: 2,
                                              createdAtUnix: 2), name: "会议")
        await engine.voices.enqueue([.init(revision: String(repeating: "a", count: 64), rows: [first, second],
                                          next_cursor: nil, can_create_key: nil)])
        await model.refreshProfiles()
        model.selectPersonalVoice(profileID: id, version: 1)
        model.setVoice(GeminiVoice("Kore"))
        await model.perform(.compare(second))
        let output = PreviewOutput()
        model.personalVoicePlayer = PhysicalPreviewPlayer(routeChecker: output, player: output)
        #expect(model.personalVoice.draft?.target.id == second.id)
        model.togglePersonalVoicePreview(.converted(profileID: first.id, sample: .ja))
        #expect(model.personalVoice.preview == nil)
        model.togglePersonalVoicePreview(.converted(profileID: second.id, sample: .ja))
        #expect(model.personalVoice.preview == .converted(profileID: second.id, sample: .ja))
        model.cancelPersonalVoiceRecording()
        model.editVoice(second, as: .rename)
        model.personalVoice.draft?.input = " 日常聊天 "
        #expect(model.nameError == "name_duplicate")
        model.personalVoice.draft?.input = "日常 聊天"
        #expect(model.nameError == nil)
        #expect(await engine.voices.checks == 1)
    }

    /// [TC-MAC-731]
    @Test(arguments: [0, 1, 2])
    func pendingChange_duringUse_preservesGlobal(_ change: Int) async throws {
        defer { defaults.cleanup() }
        let model = makeModel()
        _ = await engine.voices.extract("fixture")
        await model.refreshProfiles()
        let row = try #require(model.personalVoice.snapshot?.rows.first)
        let app = "org.call"
        model.setVoice(GeminiVoice("Kore"))
        model.saveMeetingPreference(bundleID: app, language: "ja", voice: GeminiVoice("Puck"))
        model.selectMeetingApps([app])
        try #require(model.pendingMeetingAppID == app)
        await engine.voices.holdCheck()
        let use = Task { await model.perform(.use(row)) }
        for _ in 0..<1000 {
            if await engine.voices.checking { break }
            await Task.yield()
        }
        #expect(await engine.voices.checking)
        switch change {
        case 0: model.saveMeetingPreference(bundleID: app, language: "en", voice: nil)
        case 1: model.removeMeetingPreference(bundleID: app)
        default: model.clearMeetingPreferences()
        }
        await engine.voices.releaseCheck()
        await use.value
        #expect(model.pendingMeetingAppID == nil)
        #expect(model.selectedGeminiVoiceForCheckmark?.name == "Kore")
        await model.perform(.use(row))
        #expect(model.selectedVoiceSource == .personal(profileID: id, version: 1))
    }

    /// [TC-MAC-732]
    @Test func preview_missingSample_keepsFaultLocalAndRetries() async throws {
        defer { defaults.cleanup(); try? FileManager.default.removeItem(at: root) }
        let model = makeModel()
        _ = await engine.voices.extract("fixture")
        await model.refreshProfiles()
        let row = try #require(model.personalVoice.snapshot?.rows.first)
        await model.perform(.compare(row))
        model.personalVoice.draft?.input = "保留草稿"
        let output = PreviewOutput()
        let player = PhysicalPreviewPlayer(routeChecker: output, player: output)
        model.personalVoicePlayer = player
        let status = model.personalVoice.status
        let previous = model.lastErrorMessage
        model.togglePersonalVoicePreview(.original(.en), sampleDirectory: { root })
        #expect(player.errorMessage != nil)
        #expect(model.personalVoice.status == status && model.lastErrorMessage == previous)
        model.togglePersonalVoicePreview(.original(.en))
        #expect(output.playing && player.errorMessage == nil)
        for _ in 0..<2 {
            model.togglePersonalVoicePreview(.converted(profileID: id, sample: .en))
            #expect(player.active && player.errorMessage == nil)
            let deadline = ContinuousClock.now + .seconds(2)
            while player.active && ContinuousClock.now < deadline { await Task.yield() }
            #expect(player.errorMessage != nil && !output.playing)
            #expect(model.personalVoice.draft?.target == row && model.personalVoice.draft?.input == "保留草稿")
            #expect(model.personalVoice.status == status && model.lastErrorMessage == previous)
        }
        model.stopAllVoicePreviews(reason: .voiceSwitch)
        #expect(player.errorMessage == nil && model.personalVoice.preview == nil)
    }
}

extension PersonalVoiceTests {
    /// [TC-MAC-734]
    @Test func installerBusy_blocksPreviewAndRuntimeChecks_untilIdle() async throws {
        defer { defaults.cleanup() }
        let model = makeModel()
        let output = PreviewOutput()
        model.personalVoicePlayer = PhysicalPreviewPlayer(routeChecker: output, player: output)
        _ = await engine.voices.extract("fixture")
        await model.refreshProfiles()
        let row = try #require(model.personalVoice.snapshot?.rows.first)
        model.personalVoice.installerStatus = .running(.init(stage: .importing))
        await model.perform(.recheck)
        await model.perform(.use(row))
        #expect(await engine.voices.checks == 0)
        #expect(model.personalVoiceProfileID == nil)
        model.editVoice(row, as: .compare)
        model.togglePersonalVoicePreview(.original(.en))
        #expect(!output.playing && model.personalVoice.preview == nil)
        model.togglePersonalVoicePreview(.converted(profileID: id, sample: .en))
        #expect(!model.personalVoicePlayer.active && model.personalVoice.preview == nil)
        #expect(model.lastErrorMessage?.contains("X-VC") == true)
        await model.finishComparison(.use)
        #expect(await engine.voices.checks == 0)
        #expect(model.personalVoice.draft?.target == row)
        model.personalVoice.installerStatus = .idle
        model.togglePersonalVoicePreview(.original(.en))
        #expect(output.playing)
        model.stopAllVoicePreviews()
    }

    @MainActor
    private final class PendingPreview {
        var continuation: CheckedContinuation<URL, Never>?

        func render() async -> URL {
            await withCheckedContinuation { continuation = $0 }
        }
    }

    /// [TC-MAC-737]
    @Test(arguments: [true, false], [true, false])
    func preview_lifecycleIntervenes_stopsAndDiscardsLateAudio(converted: Bool, uninstall: Bool) async throws {
        defer { defaults.cleanup(); try? FileManager.default.removeItem(at: root) }
        let model = makeModel(offline: true)
        model.xvcInstaller = XvcRuntimeInstaller(
            installRoot: root.appendingPathComponent("xvc"), stagingRoot: root.appendingPathComponent("stage"),
            verifyRuntime: { _ in throw CancellationError() })
        let output = PreviewOutput()
        let player = PhysicalPreviewPlayer(routeChecker: output, player: output)
        model.personalVoicePlayer = player
        defer { player.stop() }
        let directory = root.appendingPathComponent("tasks/test")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let file = directory.appendingPathComponent("preview.wav")
        let pending = PendingPreview()
        if converted {
            try Data([1]).write(to: file)
            model.personalVoice.preview = .converted(profileID: id, sample: .en)
            player.playConverted(isSessionRunning: false, isPTTPressed: false) { await pending.render() }
            let deadline = ContinuousClock.now + .seconds(2)
            while pending.continuation == nil && ContinuousClock.now < deadline { await Task.yield() }
            #expect(pending.continuation != nil)
        } else {
            let sample = PersonalVoicePreviewSample.en
            try Data([1]).write(to: root.appendingPathComponent(sample.rawValue + ".wav"))
            model.togglePersonalVoicePreview(.original(sample), sampleDirectory: { root })
        }
        #expect(player.active && model.personalVoice.preview != nil)
        #expect(output.playing == !converted)
        let operation: Task<Void, Never>?
        if uninstall {
            let removed = await model.uninstallXvcRuntime()
            #expect(removed)
            operation = nil
        } else {
            operation = model.importXvcLocalDirectory(root.appendingPathComponent("missing"))
            #expect(operation != nil)
        }
        #expect(!output.playing && !player.active && model.personalVoice.preview == nil)
        await operation?.value
        if converted {
            #expect(FileManager.default.fileExists(atPath: file.path))
            pending.continuation?.resume(returning: file)
            let deadline = ContinuousClock.now + .seconds(2)
            while FileManager.default.fileExists(atPath: file.path) && ContinuousClock.now < deadline {
                await Task.yield()
            }
            #expect(!FileManager.default.fileExists(atPath: directory.path))
        }
        #expect(output.playCount == (converted ? 0 : 1))
        #expect(!output.playing && !player.active && model.personalVoice.preview == nil)
    }

    /// [TC-MAC-735]
    @Test(arguments: [true, false])
    func runtimeCheck_lifecycleIntervenes_discardsLateResult(_ uninstall: Bool) async throws {
        defer { defaults.cleanup(); try? FileManager.default.removeItem(at: root) }
        let model = makeModel()
        model.xvcInstaller = XvcRuntimeInstaller(
            installRoot: root.appendingPathComponent("xvc"), stagingRoot: root.appendingPathComponent("stage"),
            verifyRuntime: { _ in throw CancellationError() })
        _ = await engine.voices.extract("fixture")
        await model.refreshProfiles()
        let row = try #require(model.personalVoice.snapshot?.rows.first)
        await engine.voices.setReady(uninstall)
        await engine.voices.holdCheck()
        let task = Task { await model.perform(uninstall ? .use(row) : .recheck) }
        let deadline = ContinuousClock.now + .seconds(2)
        while !(await engine.voices.checking) && ContinuousClock.now < deadline { await Task.yield() }
        #expect(await engine.voices.checking)
        if uninstall {
            let removed = await model.uninstallXvcRuntime()
            #expect(removed)
        } else {
            let operation = model.importXvcLocalDirectory(root.appendingPathComponent("missing"))
            #expect(operation != nil)
            await operation?.value
        }
        await engine.voices.releaseCheck()
        await task.value
        #expect(model.personalVoice.runtime == nil)
        #expect(model.personalVoice.runtimeFault == nil)
        #expect(model.personalVoiceProfileID == nil)
    }

    /// [TC-MAC-736]
    @Test func lifecycle_recordingOrExtracting_blocksUntilFinished() throws {
        defer { defaults.cleanup(); try? FileManager.default.removeItem(at: root) }
        let recorder = PersonalVoiceRecorder(profileRoot: root, capture: RecordingCapture())
        let model = AppModel(settingsStore: store, keychainStore: InMemoryKeychainStore(),
                             hotkeyController: FakeHotkeyController(), engineClient: engine,
                             personalVoiceRecorder: recorder)
        try recorder.start(taskID: "capture", consentConfirmed: true)
        #expect(model.xvcLifecycleBlocked)
        recorder.cancel()
        model.personalVoice.step = .extracting("capture")
        #expect(model.xvcLifecycleBlocked)
        model.cancelPersonalVoiceRecording()
        #expect(!model.xvcLifecycleBlocked)
    }
}
