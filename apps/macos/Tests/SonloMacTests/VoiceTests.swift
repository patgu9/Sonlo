import Foundation
import Testing
@testable import SonloMacCore

@MainActor
struct VoiceTests {
    @Test func voiceGrammar() {
        let longest = "A" + String(repeating: "b", count: 63)
        #expect(GeminiVoice(longest) != nil)
        for bad in ["", "novel", "AA", "A1", "Ā", "A-b", "A/", "A\n", longest + "b"] {
            #expect(GeminiVoice(bad) == nil)
        }
    }

    @Test func voiceDirectoryFiltersPagesAndProtectsCredentials() async throws {
        var urls: [String] = []
        let catalog = GeminiVoiceCatalog { request in
            #expect(request.httpMethod == "GET")
            #expect(request.allHTTPHeaderFields?.count == 1)
            #expect(request.value(forHTTPHeaderField: "x-goog-api-key") == "fixture")
            urls.append(request.url?.absoluteString ?? "")
            if urls.count == 1 {
                return Data(#"""
                {"voices":[
                  {"type":"prebuilt","id":"novel","display_name":"Novel","gender":"female","pitch":"high"},
                  {"type":"custom","id":"private","display_name":"Private"},
                  {"type":"prebuilt","id":"us-test","display_name":"Test"},
                  {"type":"prebuilt","id":"bad-name","display_name":"Bad-name"},
                  {"type":"prebuilt","id":"other","display_name":"Different"}],
                 "next_page_token":"x&key=bad+#"}
                """#.utf8)
            }
            return Data(#"""
            {"voices":[{"type":"prebuilt","id":"novel","displayName":"Novel"},
                       {"type":"prebuilt","id":"alpha","displayName":"Alpha","gender":"male","pitch":"low"}]}
            """#.utf8)
        }
        let entries = try await catalog.fetch(key: "fixture")
        #expect(entries.map { $0.voice.name } == ["Alpha", "Novel"])
        #expect(entries.map(\.hint) == ["男声 · 低音", "女声 · 高音"])
        let base = "https://generativelanguage.googleapis.com/v1beta/voices?type=prebuilt&language_code=en-US&page_size=1000"
        #expect(urls == [base, base + "&page_token=x%26key%3Dbad%2B%23"])
        let loop = GeminiVoiceCatalog { _ in Data(#"{"voices":[],"nextPageToken":"same"}"#.utf8) }
        await #expect(throws: (any Error).self) { try await loop.fetch(key: "fixture") }
    }

    @Test func voicePreviewStopsRecoversAndIgnoresStaleResults() async throws {
        let a = try #require(GeminiVoice("Alpha"))
        let b = try #require(GeminiVoice("Beta"))
        var pending: CheckedContinuation<Data, Never>?
        var playing = false
        var completions: [@MainActor (Bool) -> Void] = []
        var attempts = 0
        let preview = VoicePreviewController(request: { request in
            #expect(request.allHTTPHeaderFields?.isEmpty != false)
            #expect(request.httpMethod == "GET")
            let base = "https://www.gstatic.com/aistudio/voices/samples/"
            if request.url?.absoluteString == base + "Alpha.wav" {
                return await withCheckedContinuation { pending = $0 }
            }
            #expect(request.url?.absoluteString == base + "Beta.wav")
            attempts += 1
            if attempts == 2 { throw URLError(.notConnectedToInternet) }
            return Data([2])
        }, play: { data, completion in
            #expect(!playing)
            #expect(data == Data([2]))
            playing = true
            completions.append(completion)
            return { playing = false }
        })
        let stale = Task { await preview.toggle(a) }
        for _ in 0..<100 where pending == nil { await Task.yield() }
        let download = try #require(pending)
        await preview.toggle(b)
        download.resume(returning: Data([1]))
        await stale.value
        #expect(preview.active == b && playing)
        await preview.toggle(b)
        #expect(!playing && preview.active == nil)
        await preview.toggle(b)
        #expect(preview.failed && !playing)
        await preview.toggle(b)
        #expect(!preview.failed && playing)
        completions.first?(true)
        #expect(preview.active == b)
        completions.last?(true)
        #expect(preview.active == nil)
        playing = false
        await preview.toggle(b)
        preview.stop()
        #expect(!playing && preview.active == nil)
    }
}

@MainActor
struct SharedVoiceTests {
    @Test func personalSelectionLeavesDefaultAndGeminiUnchecked() throws {
        let kore = try #require(GeminiVoice("Kore"))
        let rows = VoiceListOrdering.rows(catalog: [.init(voice: kore, hint: "")],
                                          selected: nil, isDefaultSelected: false)
        #expect(rows.filter(\.selected).isEmpty)
    }

    @Test func importUsesRawModelOnlyOnce() throws {
        let both = ["live-prompt", "live-translate"]
        let cases: [(String, [String]?, String, String)] = [
            ("live-prompt", both, "Kore", "Kore"), ("live-translate", both, "Kore", "Puck"),
            ("live-prompt", ["live-prompt"], "Kore", "Kore"),
            ("live-prompt", nil, "Kore", ""), ("live-prompt", [], "Kore", ""),
            ("live-prompt", ["live-translate"], "Kore", ""),
            ("live-prompt", both, "bad/id", ""), ("unknown", both, "Kore", ""), ("", both, "Kore", ""),
            ("live-translate", both, "Sadaltager", "")
        ]
        for (raw, enabled, name, expected) in cases {
            let suite = EphemeralUserDefaults()
            defer { suite.cleanup() }
            let defaults = suite.defaults
            let legacy = ["live-prompt": name, "live-translate": name == "Sadaltager" ? "" : "Puck"]
            defaults.set(legacy, forKey: "sonlo.settings.voices")
            if let enabled { defaults.set(enabled, forKey: "sonlo.settings.enabledModels") }
            if !raw.isEmpty { defaults.set(raw, forKey: "sonlo.settings.defaultModel") }
            let store = UserDefaultsSettingsStore(userDefaults: defaults)
            var settings = store.load()
            #expect(settings.geminiVoice?.name == GeminiVoice(expected)?.name)
            #expect(defaults.string(forKey: "sonlo.settings.geminiVoice") == expected)
            settings.enabledModels = [.livePrompt, .liveTranslate]
            settings.defaultModel = .liveTranslate
            store.save(settings)
            #expect(store.load().geminiVoice?.name == GeminiVoice(expected)?.name)
            settings.geminiVoice = nil
            store.save(settings)
            for _ in 0..<2 {
                #expect(UserDefaultsSettingsStore(userDefaults: defaults).load().geminiVoice == nil)
                #expect(defaults.string(forKey: "sonlo.settings.geminiVoice") == "")
                #expect(defaults.dictionary(forKey: "sonlo.settings.voices") as? [String: String] == legacy)
            }
            defaults.set("invalid", forKey: "sonlo.settings.geminiVoice")
            #expect(store.load().geminiVoice == nil)
        }
    }

    /// [TC-MAC-740]
    @Test func voiceListOrdering_stableOrderAndSearch_keepsSelectionInPlace() throws {
        let aoede = try #require(GeminiVoice("Aoede"))
        let kore = try #require(GeminiVoice("Kore"))
        let puck = try #require(GeminiVoice("Puck"))
        let zephyr = try #require(GeminiVoice("Zephyr"))
        let entries = [
            VoiceEntry(voice: aoede, hint: "女声 · 轻快自然"),
            VoiceEntry(voice: kore, hint: "女声 · 清晰干练"),
            VoiceEntry(voice: puck, hint: "男声 · 明快活泼"),
            VoiceEntry(voice: zephyr, hint: "女声 · 温暖低音")
        ]
        for selection in [zephyr, puck, kore] {
            let rows = VoiceListOrdering.rows(catalog: entries, selected: selection)
            #expect(rows.map(\.id) == [nil, aoede, kore, puck, zephyr])
            #expect(rows.filter(\.selected).map(\.id) == [selection])
            let gemini = VoiceListOrdering.geminiRows(catalog: entries, selected: selection, query: "")
            #expect(gemini.map(\.id) == [aoede, kore, puck, zephyr])
            #expect(gemini.filter(\.selected).map(\.id) == [selection])
            #expect(gemini.last?.hint == "女声 · 温暖低音")
            let offline = VoiceListOrdering.geminiRows(catalog: [], selected: selection, query: "")
            #expect(offline.map(\.id) == [selection])
            #expect(offline.map(\.selected) == [true])
        }
        let reset = VoiceListOrdering.rows(catalog: entries, selected: nil)
        #expect(reset.map(\.id) == [nil, aoede, kore, puck, zephyr])
        #expect(reset.map(\.selected) == [true, false, false, false, false])

        // Case-insensitive search by name and style hint without reordering (F5-AC13, F5-E23)
        let byName = VoiceListOrdering.geminiRows(catalog: entries, selected: kore, query: "  KOR ")
        #expect(byName.map(\.id) == [kore])
        #expect(byName.map(\.selected) == [true])

        let byHint = VoiceListOrdering.geminiRows(catalog: entries, selected: zephyr, query: "温暖")
        #expect(byHint.map(\.id) == [zephyr])
        #expect(byHint.map(\.selected) == [true])

        let bySharedHint = VoiceListOrdering.geminiRows(catalog: entries, selected: zephyr, query: "女声")
        #expect(bySharedHint.map(\.id) == [aoede, kore, zephyr])
        #expect(bySharedHint.filter(\.selected).map(\.id) == [zephyr])

        let empty = VoiceListOrdering.geminiRows(catalog: entries, selected: kore, query: "nonexistent-voice")
        #expect(empty.isEmpty)
    }

    /// [TC-MAC-741]
    @Test func voicePageState_tabSwitch_neverMutatesSavedSelection() throws {
        let kore = try #require(GeminiVoice("Kore"))
        let suite = EphemeralUserDefaults()
        defer { suite.cleanup() }
        let engine = FakeEngineClient()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: suite.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "fixture"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )
        model.voicePage = VoicePageState(catalog: GeminiVoiceCatalog { _ in Data(#"{"voices":[]}"#.utf8) })
        model.setVoice(kore)
        model.selectedSection = .voice
        model.voicePage.setWindowVisible(true, model: model)
        #expect(model.voicePage.selectedTab == .gemini)
        model.voicePage.selectedTab = .personal
        #expect(model.selectedVoiceSource == .gemini(kore))
        model.voicePage.selectedTab = .defaultVoice
        #expect(model.selectedVoiceSource == .gemini(kore))
        model.voicePage.selectedTab = .gemini
        #expect(model.selectedVoiceSource == .gemini(kore))
        model.voicePage.setWindowVisible(false, model: model)
    }

    /// [TC-MAC-742]
    @Test func geminiVoiceCatalog_styleMetadataAndSearch_matchesNameAndStyle() async throws {
        let catalog = GeminiVoiceCatalog { _ in
            Data(#"""
            {"voices":[
              {"type":"prebuilt","id":"kore","display_name":"Kore","gender":"female","pitch":"medium"},
              {"type":"prebuilt","id":"sulafat","display_name":"Sulafat","gender":"female","pitch":"low"},
              {"type":"prebuilt","id":"charon","display_name":"Charon","gender":"male","pitch":"low"}
            ]}
            """#.utf8)
        }
        let entries = try await catalog.fetch(key: "fixture")
        let kore = try #require(GeminiVoice("Kore"))
        let sulafat = try #require(GeminiVoice("Sulafat"))
        let byStyle = VoiceListOrdering.geminiRows(catalog: entries, selected: kore, query: "清晰干练")
        #expect(byStyle.map(\.id) == [kore])
        let byWarm = VoiceListOrdering.geminiRows(catalog: entries, selected: kore, query: "温暖")
        #expect(byWarm.map(\.id) == [sulafat])
        let byPitch = VoiceListOrdering.geminiRows(catalog: entries, selected: kore, query: "低音")
        #expect(byPitch.map { $0.id?.name } == ["Charon", "Sulafat"])
    }

    /// [TC-MAC-743]
    @Test func voicePageState_loadCatalogIfNeeded_recoversFromNeedsSetupAndFailed() async throws {
        let suite = EphemeralUserDefaults()
        defer { suite.cleanup() }
        var attempts = 0
        let catalog = GeminiVoiceCatalog { _ in
            attempts += 1
            if attempts == 1 { throw URLError(.notConnectedToInternet) }
            if attempts == 2 { return Data(#"{"voices":[]}"#.utf8) }
            return Data(#"{"voices":[{"type":"prebuilt","id":"kore","display_name":"Kore"}]}"#.utf8)
        }
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: suite.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: nil),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: FakeEngineClient()
        )
        model.voicePage = VoicePageState(catalog: catalog)
        model.selectedSection = .voice
        model.voicePage.setWindowVisible(true, model: model)
        #expect(model.voicePage.state == .needsSetup && attempts == 0)
        model.selectedSection = .apiKey
        #expect(model.saveAPIKey("fixture"))
        model.selectedSection = .general
        // First General editor load recovers from .needsSetup -> hits failure
        model.voicePage.loadCatalogIfNeeded(model)
        for _ in 0..<200 where model.voicePage.state == .loading { await Task.yield() }
        #expect(model.voicePage.state == .failed && attempts == 1)
        // Second load recovers from .failed -> hits empty
        model.voicePage.loadCatalogIfNeeded(model)
        for _ in 0..<200 where model.voicePage.state == .loading { await Task.yield() }
        #expect(model.voicePage.state == .empty && attempts == 2)
        // Third load recovers from .empty -> loads Kore
        model.voicePage.loadCatalogIfNeeded(model)
        for _ in 0..<200 where model.voicePage.state == .loading { await Task.yield() }
        #expect(model.voicePage.entries.map(\.voice.name) == ["Kore"] && attempts == 3)
        // Already loaded -> deduplicated (no extra request)
        model.voicePage.loadCatalogIfNeeded(model)
        #expect(attempts == 3)
        model.voicePage.setWindowVisible(false, model: model)
    }

    /// [TC-MAC-744]
    @Test func appModel_effectiveVoiceAndEngineState_stayConsistent() async throws {
        let suite = EphemeralUserDefaults()
        defer { suite.cleanup() }
        let engine = FakeEngineClient()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: suite.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "fixture"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine,
            profileKeyStore: FixtureProfileKeys()
        )
        let kore = try #require(GeminiVoice("Kore"))
        let puck = try #require(GeminiVoice("Puck"))
        let catalogData = Data(#"{"voices":[{"type":"prebuilt","id":"puck","display_name":"Puck"}]}"#.utf8)
        model.voicePage = VoicePageState(catalog: GeminiVoiceCatalog { _ in catalogData })
        model.selectedSection = .voice
        model.voicePage.setWindowVisible(true, model: model)
        for _ in 0..<200 where model.voicePage.state == .loading { await Task.yield() }
        try #require(model.voicePage.entries.map(\.voice) == [puck])

        // Removed Gemini preset falls back to default voice in effective display (F5-AC8)
        model.setVoice(kore)
        #expect(model.effectiveVoiceName == "默认音色")
        #expect(model.effectiveVoiceSourceLabel == "默认")

        // Personal voice named "Kore" vs Gemini preset "Puck" disambiguates source labels (F5-AC12)
        let personalID = FakePersonalVoices.profile.id
        let sameNameRow = NamedVoice(summary: FakePersonalVoices.profile, name: "Kore")
        model.personalVoice.snapshot = .init(revision: String(repeating: "a", count: 64), rows: [sameNameRow], canCreateKey: false)
        model.setModelEnabled(.liveTranslate, enabled: true)
        model.setDefaultModel(.liveTranslate)
        model.selectPersonalVoice(profileID: personalID, version: 1)
        #expect(model.effectiveVoiceName == "Kore")
        #expect(model.effectiveVoiceSourceLabel == "个人音色")
        #expect(model.effectiveModelSummary.contains(TranslationModel.livePrompt.title))

        // Pending meeting override overrides effective voice & model while keeping global selection intact (F5-AC8)
        #expect(model.saveMeetingPreference(bundleID: "us.zoom.xos", language: "ja", voice: puck))
        model.selectMeetingApps(["us.zoom.xos"])
        #expect(model.effectiveVoiceName == "Puck")
        #expect(model.effectiveVoiceSourceLabel == "Gemini 预设")
        #expect(model.effectiveModelSummary == TranslationModel.liveTranslate.title)
        #expect(model.selectedVoiceSource == .personal(profileID: personalID, version: 1))

        // Engine readiness badge and tier visibility stay unified across unchecked/preparing/ready/verificationFailed (F5-AC4, F5-AC7)
        #expect(model.xvcRuntimeDisplayState == .unchecked && !model.isPersonalVoiceEngineReadyForTier)
        model.personalVoice.status = .preparing(stepMs: 160)
        #expect(model.xvcRuntimeDisplayState == .unchecked && !model.isPersonalVoiceEngineReadyForTier)
        model.personalVoice.status = .ready(profileID: personalID, stepMs: 160)
        #expect(model.xvcRuntimeDisplayState == .ready && model.isPersonalVoiceEngineReadyForTier)
        model.personalVoice.runtimeFault = .init(
            code: "checksum_mismatch",
            message: SessionFailureMapper.chineseMessage(forSafeCode: "checksum_mismatch"),
            kind: .runtimeMissing(expectedDir: "/tmp/xvc")
        )
        #expect(model.xvcRuntimeDisplayState == .verificationFailed && !model.isPersonalVoiceEngineReadyForTier)

        // Active personal-voice session uses Gemini Live during preparing & running even when defaultModel is Live Translate (F5-AC8)
        model.selectMeetingApps([])
        model.personalVoice.runtimeFault = nil
        model.startSession()
        let session = try #require(engine.snapshotState().sessions.last)
        session.emit(.message(.event(.preparingVoice(stepMs: 160))))
        await withCheckedContinuation { continuation in DispatchQueue.main.async { continuation.resume() } }
        #expect(model.defaultModel == .liveTranslate)
        #expect(model.activeSessionModelTitle == TranslationModel.livePrompt.title)
        session.emit(.message(.event(.sessionReady(targetLang: "en", route: "", aecStatus: "", confirmed:
            .init(pipeline: .livePrompt, modelID: "live", inputDevice: nil, monitorSpeakers: false,
                  voice: nil, personalVoiceID: personalID, personalVoiceStepMs: 160)))))
        await withCheckedContinuation { continuation in DispatchQueue.main.async { continuation.resume() } }
        #expect(model.activeSessionModelTitle == TranslationModel.livePrompt.title)
        model.stopSession()
        model.voicePage.setWindowVisible(false, model: model)
    }
}
