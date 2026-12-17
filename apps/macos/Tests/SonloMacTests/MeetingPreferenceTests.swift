import Foundation
import Testing
@testable import SonloMacCore

@MainActor
struct MeetingPreferenceTests {
    private let suite = EphemeralUserDefaults()
    private let engine = FakeEngineClient()
    private let mic = FakeMicrophonePermissionProvider(state: .authorized)
    private let keys = InMemoryKeychainStore(initialKey: "fixture")
    private let hotkey = FakeHotkeyController()
    private let a = "com.example.a"
    private let b = "com.example.b"
    private let key = "sonlo.settings.meetingPreferences"
    private var store: UserDefaultsSettingsStore { UserDefaultsSettingsStore(userDefaults: suite.defaults) }

    private func open() -> AppModel {
        let permission = FakeModifierMonitoringPermissionProvider()
        permission.authorized = true
        hotkey.fnPermission = permission
        return AppModel(settingsStore: store, keychainStore: keys, microphonePermissionProvider: mic,
                        hotkeyController: hotkey, hotkeyConflictChecker: FakeHotkeyConflictChecker(),
                        modifierPermissionProvider: permission, engineClient: engine)
    }

    private func prepared() -> AppModel {
        let model = open()
        model.setTargetLanguage("en")
        model.setVoice(GeminiVoice("Aoede"))
        model.saveMeetingPreference(bundleID: " COM.Example.A ", language: " JA ", voice: GeminiVoice("Kore"))
        model.saveMeetingPreference(bundleID: b, language: "fr", voice: nil)
        return model
    }

    @Test func meetingStorageIsolationPreservesRawGlobalValues() throws {
        defer { suite.cleanup() }
        suite.defaults.set("optionSpace", forKey: "sonlo.settings.hotkeyPreset")
        suite.defaults.set(" EN ", forKey: "sonlo.settings.targetLanguage")
        let model = open()
        func globals() -> NSDictionary {
            var domain = suite.defaults.persistentDomain(forName: suite.suiteName) ?? [:]
            domain.removeValue(forKey: key)
            return domain as NSDictionary
        }
        let original = globals()
        try #require(original["sonlo.settings.hotkeyPreset"] as? String == "optionSpace")
        try #require(original["sonlo.settings.monitorSpeakers"] == nil)
        #expect(model.saveMeetingPreference(bundleID: a, language: "ja", voice: nil))
        #expect(globals() == original)
        #expect(model.saveMeetingPreference(bundleID: a, language: "de", voice: GeminiVoice("Kore")))
        #expect(globals() == original)
        #expect(model.saveMeetingPreference(bundleID: b, language: "fr", voice: nil))
        model.removeMeetingPreference(bundleID: a)
        #expect(globals() == original)
        model.clearMeetingPreferences()
        #expect(globals() == original)
    }

    @Test func meetingStorageIsolationGlobalSaveCannotRestoreClearedRecords() {
        defer { suite.cleanup() }
        let first = prepared()
        open().clearMeetingPreferences()
        #expect(store.load().meetingPreferences.isEmpty)
        first.setHideHUDWhenIdle(true)
        #expect(store.load().hideHUDWhenIdle)
        #expect(store.load().meetingPreferences.isEmpty)
        #expect(suite.defaults.object(forKey: key) == nil)
    }

    @Test func meetingStorageIsolationGlobalSavePreservesNewRecords() {
        defer { suite.cleanup() }
        let first = open()
        #expect(open().saveMeetingPreference(bundleID: a, language: "ja", voice: GeminiVoice("Kore")))
        first.setHideHUDWhenIdle(true)
        #expect(store.load().hideHUDWhenIdle)
        #expect(store.load().meetingPreferences == [a: MeetingPreference(targetLanguage: "ja", voiceName: "Kore")])
    }

    @Test func recordsValidateUpdateAndClearAcrossLaunches() throws {
        defer { suite.cleanup() }
        let model = prepared()
        model.selectMeetingApps([a])
        model.setHideHUDWhenIdle(true)
        let reopened = open()
        #expect(reopened.pendingMeetingAppID == nil)
        #expect(reopened.targetLanguage == "en" && reopened.geminiVoice?.name == "Aoede")
        #expect(reopened.meetingPreferences == [
            a: MeetingPreference(targetLanguage: "ja", voiceName: "Kore"),
            b: MeetingPreference(targetLanguage: "fr", voiceName: nil)
        ])
        for id in [" ", "a", ".com.a", "com..a", "com.a.", "/a.b", "https://a.b", "com.中", "a.b_c", "a.K"] {
            #expect(!reopened.saveMeetingPreference(bundleID: id, language: "ja", voice: nil))
        }
        #expect(!reopened.saveMeetingPreference(bundleID: a, language: "invalid", voice: nil))
        #expect(store.load().meetingPreferences == model.meetingPreferences)
        reopened.selectMeetingApps([a])
        #expect(reopened.saveMeetingPreference(bundleID: a.uppercased(), language: "de", voice: nil))
        #expect(reopened.pendingMeetingAppID == nil)
        #expect(open().meetingPreferences[a] == MeetingPreference(targetLanguage: "de", voiceName: nil))
        reopened.selectMeetingApps([a])
        reopened.removeMeetingPreference(bundleID: a.uppercased())
        #expect(reopened.pendingMeetingAppID == nil)
        #expect(Array(open().meetingPreferences.keys) == [b])
        reopened.selectMeetingApps([b])
        reopened.clearMeetingPreferences()
        #expect(reopened.pendingMeetingAppID == nil)
        #expect(open().meetingPreferences.isEmpty)
        #expect(suite.defaults.object(forKey: key) == nil)
        #expect(engine.snapshotState().configs.isEmpty)
        #expect(mic.requestCallCount == 0)
    }

    @Test func corruptRecordsAndAmbiguousIDsStayIsolated() {
        defer { suite.cleanup() }
        let model = prepared()
        let raw: [String: Any] = [
            a: ["targetLanguage": "ja"], a.uppercased(): ["targetLanguage": "fr"],
            "wrong": ["targetLanguage": "ja"], "com.bad": ["targetLanguage": "xx"],
            "com.invalid": 4, "com.number": ["targetLanguage": "de", "voiceName": 3],
            " ORG.Call-2 ": ["targetLanguage": " JA ", "voiceName": "bad/name"]
        ]
        suite.defaults.set(raw, forKey: key)
        let reopened = open()
        #expect(reopened.meetingPreferences == ["org.call-2": MeetingPreference(targetLanguage: "ja", voiceName: "bad/name")])
        reopened.selectMeetingApps(["org.call-2"])
        reopened.startSession()
        #expect(engine.snapshotState().configs.last?.targetLang == "ja")
        #expect(engine.snapshotState().configs.last?.voice?.name == "Aoede")
        reopened.stopSession()
        #expect(model.targetLanguage == "en")
    }

    @Test func bothModelsUseOnlyOneDistinctKnownCandidateOnce() {
        defer { suite.cleanup() }
        let model = prepared()
        for pipeline in TranslationModel.allCases {
            model.setDefaultModel(pipeline)
            for ids in [[], ["com.unknown"], [a, b], [a, ""], [a, "org.unknown"], [a, a.uppercased()], [b]] {
                model.selectMeetingApps([a])
                model.selectMeetingApps(ids)
                model.startSession()
                let config = engine.snapshotState().configs.last
                #expect(config?.pipeline == pipeline)
                let duplicate = ids == [a, a.uppercased()]
                #expect(config?.targetLang == (duplicate ? "ja" : ids == [b] ? "fr" : "en"))
                #expect(config?.voice?.name == (duplicate ? "Kore" : ids == [b] ? nil : "Aoede"))
                #expect(model.pendingMeetingAppID == nil)
                model.stopSession()
            }
        }
    }

    @Test func knownCatalogFiltersBothChoicesWithoutExtraRequests() async throws {
        defer { suite.cleanup() }
        let model = prepared()
        model.selectedSection = .voice
        for names in [["Aoede", "Kore"], ["Aoede"], ["Puck"], []] {
            var requests = 0
            let data = try JSONSerialization.data(withJSONObject: ["voices": names.map {
                ["type": "prebuilt", "id": $0.lowercased(), "display_name": $0]
            }])
            model.voicePage = VoicePageState(catalog: GeminiVoiceCatalog { _ in requests += 1; return data })
            model.voicePage.setWindowVisible(true, model: model)
            for _ in 0..<200 where model.voicePage.state == .loading { await Task.yield() }
            try #require(names.isEmpty ? model.voicePage.state == .empty : model.voicePage.entries.count == names.count)
            model.selectMeetingApps([a])
            model.startSession()
            #expect(engine.snapshotState().configs.last?.targetLang == "ja")
            #expect(engine.snapshotState().configs.last?.voice?.name == (names.contains("Kore") ? "Kore" : names.contains("Aoede") ? "Aoede" : nil))
            model.stopSession()
            await Task.yield()
            #expect(requests == 1)
            model.startSession()
            #expect(engine.snapshotState().configs.last?.voice?.name == (names.contains("Aoede") ? "Aoede" : nil))
            model.stopSession()
        }
    }

    @Test func runningAndHeldSelectionsNeverSwitchOrQueue() async throws {
        defer { suite.cleanup() }
        let model = prepared()
        model.selectMeetingApps([a])
        await Task.yield()
        #expect(engine.snapshotState().configs.isEmpty && !model.isPTTPressed)
        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        model.selectMeetingApps([b])
        #expect(session.commands().isEmpty)
        hotkey.simulatePress()
        #expect(model.isPTTPressed)
        model.selectMeetingApps([b])
        model.setTargetLanguage("de")
        model.removeMeetingPreference(bundleID: a)
        model.clearMeetingPreferences()
        hotkey.simulateRelease()
        #expect(session.commands() == [.down, .up])
        #expect(model.targetLanguage == "ja" && model.pendingMeetingAppID == nil)
        model.handleSystemSafetyEvent(.screenLocked)
        #expect(session.commands() == [.down, .up, .lock])
        model.startSession()
        #expect(engine.snapshotState().configs.map(\.targetLang) == ["ja", "en"])
        model.stopSession()
    }

    @Test func eventsStayInTheirSessionAndGlobalEditsRestart() async throws {
        defer { suite.cleanup() }
        let model = prepared()
        model.selectMeetingApps([a])
        model.startSession()
        let first = try #require(engine.snapshotState().sessions.first)
        #expect(model.targetLanguage == "ja")
        func emit(_ event: FfiAppEvent, expected: String) async {
            first.emit(.message(.event(event)))
            await withCheckedContinuation { continuation in
                DispatchQueue.main.async { continuation.resume() }
            }
            #expect(model.hudLanguage == expected && model.targetLanguage == "ja")
            model.setHideHUDWhenIdle(!model.hideHUDWhenIdle)
            #expect(store.load().targetLanguage == "en" && store.load().geminiVoice?.name == "Aoede")
        }
        await emit(.sessionReady(targetLang: "de", route: "fixture", aecStatus: "off"), expected: "de")
        await emit(.stateChanged(state: .ready, stateLabel: "", targetLang: "es"), expected: "de")
        await emit(.languageChanged(targetLang: "it", ready: false), expected: "de")
        await emit(.languageChanged(targetLang: "it", ready: true), expected: "it")
        model.stopSession()
        #expect(model.targetLanguage == "en")
        model.selectMeetingApps([b])
        model.startSession()
        first.emit(.message(.event(.languageChanged(targetLang: "ja", ready: true))))
        let second = try #require(engine.snapshotState().sessions.last)
        second.emit(.message(.event(.turnCompleted(turnGen: 1, turnsCompleted: 1))))
        for _ in 0..<100 where model.turnsCompleted != 1 { await Task.yield() }
        #expect(model.turnsCompleted == 1 && model.targetLanguage == "fr")
        #expect(open().targetLanguage == "en")
        model.setTargetLanguage("en")
        #expect(engine.snapshotState().configs.map(\.targetLang) == ["ja", "fr", "en"])
        model.stopSession()
        model.selectMeetingApps([a])
        model.startSession()
        model.setTargetLanguage("ja")
        #expect(store.load().targetLanguage == "ja")
        #expect(engine.snapshotState().configs.last?.voice?.name == "Aoede")
        model.stopSession()
    }

    @Test func guardsFailureDeletionAndRestartConsumeSelection() throws {
        defer { suite.cleanup() }
        let model = prepared()
        for route in [true, false] {
            model.selectMeetingApps([a])
            mic.state = .denied
            if route { #expect(model.requestStartOrRouteToSetup() != nil) } else { model.startSession() }
            #expect(model.pendingMeetingAppID == nil)
            mic.state = .authorized
            model.startSession()
            #expect(model.targetLanguage == "en")
            model.stopSession()
        }
        model.selectMeetingApps([a])
        engine.startError = URLError(.cannotConnectToHost)
        model.startSession()
        #expect(!model.isSessionRunning && model.targetLanguage == "en")
        engine.startError = nil
        model.startSession()
        model.stopSession()
        model.selectMeetingApps([a])
        model.startSession()
        model.restartSessionIfRunning()
        model.stopSession()
        model.selectMeetingApps([a])
        model.removeMeetingPreference(bundleID: a)
        model.startSession()
        #expect(engine.snapshotState().configs.map(\.targetLang) == ["en", "en", "en", "ja", "en", "en"])
        model.stopSession()
    }
}
