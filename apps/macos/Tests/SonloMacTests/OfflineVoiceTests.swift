import Foundation
import Testing
@testable import SonloMacCore

@MainActor
struct OfflineVoiceTests {
    @Test func offlineWireDefaultsToMute() throws {
        let line = try EngineProtocolCodec.encodeLine(
            .start(apiKey: "fixture", targetLang: "en", inputDeviceUID: nil, monitorSpeakers: false)
        )
        let object = try #require(JSONSerialization.jsonObject(with: line) as? [String: Any])
        #expect(object["allow_offline_passthrough"] as? Bool == false)
        #expect(TransportState(rawValue: "OfflineMuted")?.isLiveSpeaking == false)
        #expect(TransportState.passthroughLive.canonicalLabel.contains("未翻译"))
        #expect(!SessionFailureMapper.chineseMessage(forSafeCode: "connection_degraded").contains("直通"))
        #expect(!SessionFailureMapper.chineseConnectionDegradedMessage(forSafeCode: "connection_degraded").contains("直通"))
    }

    @Test func offlineSettingsNormalizeOnlyBooleanConsent() throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }
        let key = "sonlo.settings.allowOfflinePassthrough"
        let store = UserDefaultsSettingsStore(userDefaults: ephemeral.defaults)
        for (value, expected) in [(nil, false), ("true", false), (1, false), (false, false), (true, true)] as [(Any?, Bool)] {
            ephemeral.defaults.set(value, forKey: key)
            let settings = store.load()
            ephemeral.defaults.removeObject(forKey: key)
            store.save(settings)
            let saved = try #require(ephemeral.defaults.object(forKey: key) as? NSNumber)
            #expect(CFGetTypeID(saved) == CFBooleanGetTypeID())
            #expect(saved.boolValue == expected)
        }
    }

    @Test func offlineLossClearsCaptionsAndKeepsHeldKeyThroughRecovery() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }
        let engine = FakeEngineClient()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "fixture"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )
        let kore = try #require(GeminiVoice("Kore"))
        #expect(!model.allowOfflinePassthrough)
        model.setAllowOfflinePassthrough(true)
        #expect(UserDefaultsSettingsStore(userDefaults: ephemeral.defaults).load().allowOfflinePassthrough)
        model.setVoice(kore)
        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        #expect(engine.snapshotState().configs.first?.allowOfflinePassthrough == true)
        model.setAllowOfflinePassthrough(false)
        #expect(model.allowOfflinePassthrough)
        model.handleHotkeyPressed()
        model.setAllowOfflinePassthrough(false)
        #expect(model.allowOfflinePassthrough)
        let voices = VoiceSettingsView(model: model)
        var scrolled = false
        voices.selectVoice(nil) { scrolled = true }
        #expect(!scrolled)
        model.setVoice(nil)
        model.setDefaultModel(.liveTranslate)
        model.setModelEnabled(.liveTranslate, enabled: false)
        #expect(model.geminiVoice == kore)
        #expect(model.defaultModel == .livePrompt)
        #expect(model.enabledModels.contains(.liveTranslate))
        session.emit(.message(.event(.stateChanged(state: .translating, stateLabel: "", targetLang: "en"))))
        session.emit(.message(.event(.transcriptUpdate(turnGen: 1, isInput: false, text: "old", languageCode: "en", finished: false))))
        await Task.yield()
        #expect(model.transcript.hasContent)
        for state in [TransportState.passthroughIdle, .ready] {
            session.emit(.message(.event(.stateChanged(state: state, stateLabel: "", targetLang: "en"))))
            session.emit(.message(.event(.transcriptUpdate(turnGen: 1, isInput: false, text: "late", languageCode: "en", finished: true))))
            await Task.yield()
            #expect(model.isPTTPressed)
            #expect(!model.transcript.hasContent)
            #expect(model.hudPresentationMode == .compactPill)
            #expect(MenuBarPresentation.make(from: model).statusSymbolName != "waveform.badge.mic")
        }
        model.handleHotkeyReleased()
        voices.selectVoice(kore) { scrolled = true }
        #expect(scrolled)
        model.handleHotkeyPressed()
        #expect(!model.needsFreshPress)
        #expect(!HUDCompactPillView(model: model).compactTitle.contains("松开"))
        #expect(!MenuBarPresentation.make(from: model).statusHeaderTitle.contains("松开"))
        session.emit(.message(.event(.stateChanged(state: .translating, stateLabel: "", targetLang: "en"))))
        await Task.yield()
        #expect(model.hudPresentationMode == .liveCaption)
        session.emit(.message(.event(.stateChanged(state: .passthroughIdle, stateLabel: "", targetLang: "en"))))
        await Task.yield()
        #expect(model.needsFreshPress)
        model.handleHotkeyReleased()
        model.handleHotkeyPressed()
        #expect(!model.needsFreshPress)
        #expect(!MenuBarPresentation.make(from: model).statusHeaderTitle.contains("重新按键"))
        #expect(!HUDCompactPillView(model: model).compactTitle.contains("按住"))
        #expect(MenuBarPresentation.make(from: model).statusSymbolName != "waveform.badge.mic")
        session.emit(.message(.event(.stateChanged(state: .passthroughLive, stateLabel: "", targetLang: "en"))))
        await Task.yield()
        #expect(MenuBarPresentation.make(from: model).statusHeaderTitle.contains("未翻译"))
        #expect(MenuBarPresentation.make(from: model).statusSymbolName == "waveform.badge.mic")
        model.stopSession()
    }

    @Test func offlineMutedWaitsUntilRecoveryAndOnlyInterruptedHoldsNeedRelease() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }
        let engine = FakeEngineClient()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "fixture"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )
        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        let hud = HUDCompactPillView(model: model)
        for held in [false, true] {
            if held { model.handleHotkeyPressed() }
            session.emit(.message(.event(.stateChanged(state: .offlineMuted, stateLabel: "", targetLang: "en"))))
            await Task.yield()
            if !held { model.handleHotkeyPressed() }
            #expect(hud.compactTitle == "已静音，等待重连")
            #expect(MenuBarPresentation.make(from: model).statusHeaderTitle == "Sonlo · 已静音，等待重连")
            #expect(MenuBarPresentation.make(from: model).statusSymbolName != "waveform.badge.mic")
            session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "", targetLang: "en"))))
            await Task.yield()
            #expect(model.needsFreshPress)
            #expect(hud.compactTitle.contains("松开"))
            model.handleHotkeyReleased()
            model.handleHotkeyPressed()
            #expect(!model.needsFreshPress)
            #expect(!hud.compactTitle.contains("松开"))
            model.handleHotkeyReleased()
        }
        model.stopSession()
        model.startSession()
        model.handleHotkeyPressed()
        #expect(!model.needsFreshPress)
        model.stopSession()
    }
}
