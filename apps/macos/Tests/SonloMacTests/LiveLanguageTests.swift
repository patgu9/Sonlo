import Foundation
import Testing
@testable import SonloMacCore

@MainActor
struct LiveLanguageTests {
    private final class Clock {
        var now: TimeInterval = 0
    }

    private let defaults = EphemeralUserDefaults()
    private let engine = FakeEngineClient()
    private let timer = FakeLingerTimerScheduler()
    private let linger = FakeLingerTimerScheduler()
    private let clock = Clock()
    private var store: UserDefaultsSettingsStore {
        UserDefaultsSettingsStore(userDefaults: defaults.defaults)
    }

    private func start(enabled: Bool = true, capable: Bool = true) async throws -> (AppModel, FakeEngineSessionHandle) {
        let model = AppModel(
            settingsStore: store,
            keychainStore: InMemoryKeychainStore(initialKey: "mock"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            modifierPermissionProvider: FakeModifierMonitoringPermissionProvider(),
            engineClient: engine,
            lingerTimerScheduler: linger,
            liveLanguageEnabled: enabled,
            languageTimer: timer,
            languageNow: { [clock] in clock.now }
        )
        model.setTargetLanguage("en")
        model.setDefaultModel(.liveTranslate)
        model.setVoice(GeminiVoice("Novel"))
        model.startSession()
        let session = try #require(engine.sessions.last)
        try await ready(session, capable: capable)
        return (model, session)
    }

    private func ready(_ session: FakeEngineSessionHandle, capable: Bool = true) async throws {
        let flag = capable ? #","live_language":true"# : ""
        let line = #"{"SessionReady":{"target_lang":"en","route":"mic","aec_status":"active"\#(flag)}}"#
        session.emit(.message(try EngineProtocolCodec.decodeLine(Data(line.utf8))))
        await Task.yield()
    }

    private func result(_ session: FakeEngineSessionHandle, _ id: UInt64, _ status: String, lang: String = "ja") async throws {
        let line = #"{"LanguageSwitchResult":{"request_id":\#(id),"target_lang":"\#(lang)","status":"\#(status)","through_turn_gen":7}}"#
        session.emit(.message(try EngineProtocolCodec.decodeLine(Data(line.utf8))))
        await Task.yield()
    }

    @Test func commandUsesUnsignedIDAndOneLine() throws {
        defer { defaults.cleanup() }
        let data = try EngineProtocolCodec.encodeLine(.setTargetLanguage(requestID: .max, targetLang: "ja"))
        #expect(data.last == 10)
        let json = try #require(JSONSerialization.jsonObject(with: data) as? NSDictionary)
        #expect(json == ["cmd": "set_target_language", "request_id": UInt64.max, "target_lang": "ja"] as NSDictionary)
    }

    @Test(arguments: [true, false])
    func legacyOrDisabledRestarts(enabled: Bool) async throws {
        defer { defaults.cleanup() }
        let (model, session) = try await start(enabled: enabled, capable: !enabled)
        model.targetLanguageBinding = "ja"
        #expect(session.commands() == [.stop])
        #expect(engine.sessions.count == 2)
        #expect(engine.startedConfigurations.last?.targetLang == "ja")
        #expect(store.load().targetLanguage == "ja")
    }

    @Test func onlyMatchingConfirmationCommitsAndClearsPriorTurns() async throws {
        defer { defaults.cleanup() }
        let (model, session) = try await start()
        func caption(_ turn: UInt64) async {
            session.emit(.message(.event(.transcriptUpdate(turnGen: turn, isInput: false, text: "text", languageCode: nil, finished: true))))
            session.emit(.message(.event(.turnCompleted(turnGen: turn, turnsCompleted: Int(turn)))))
            await Task.yield()
        }
        await caption(5)
        model.targetLanguageBinding = "ja"
        model.handleHotkeyPressed()
        model.setTargetLanguage("fr")
        #expect(session.commands() == [.setTargetLanguage(requestID: 1, targetLang: "ja")])
        #expect(!model.isPTTPressed)
        #expect(timer.scheduledDurations == [15])
        #expect(linger.hasPendingTimer)
        session.emit(.message(.event(.languageChanged(targetLang: "ja", ready: true))))
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "", targetLang: "ja"))))
        await Task.yield()
        try await result(session, 1, "ready", lang: "fr")
        #expect(model.targetLanguage == "en")
        #expect(store.load().targetLanguage == "en")
        clock.now = 14.999
        try await result(session, 1, "ready")
        #expect(model.targetLanguage == "ja")
        #expect(store.load().targetLanguage == "ja")
        #expect(store.load().defaultModel == .liveTranslate)
        #expect(store.load().geminiVoice?.name == "Novel")
        #expect(engine.sessions.count == 1)
        #expect(!timer.hasPendingTimer && !linger.hasPendingTimer)
        #expect(!model.isCaptionLingering && !model.transcript.hasContent)
        session.emit(.message(.event(.languageChanged(targetLang: "en", ready: true))))
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "", targetLang: "en"))))
        await caption(7)
        #expect(model.targetLanguage == "ja")
        #expect(!model.transcript.hasContent)
        #expect(model.turnsCompleted == 5)
        await caption(8)
        #expect(model.transcript.outputText == "text")
        #expect(model.turnsCompleted == 8)
        model.handleHotkeyPressed()
        model.setTargetLanguage("fr")
        #expect(session.commands().last == .down)
        #expect(model.targetLanguage == "ja")
    }

    @Test func tailAndRejectionsAllowRetryWithoutAcceptingEarlierReplies() async throws {
        defer { defaults.cleanup() }
        let (model, session) = try await start()
        session.emit(.message(.event(.stateChanged(state: .tail, stateLabel: "", targetLang: "en"))))
        await Task.yield()
        model.setTargetLanguage("ja")
        #expect(session.commands().isEmpty)
        #expect(model.lastErrorMessage != nil)
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "", targetLang: "en"))))
        await Task.yield()
        for (index, status) in ["busy", "rejected"].enumerated() {
            model.setTargetLanguage("ja")
            try await result(session, UInt64(index + 1), status)
            #expect(model.isSessionRunning && !timer.hasPendingTimer)
            #expect(model.lastErrorMessage != nil)
            #expect(store.load().targetLanguage == "en")
        }
        model.setTargetLanguage("ja")
        try await result(session, 2, "ready")
        #expect(model.targetLanguage == "en")
        try await result(session, 3, "ready")
        #expect(model.targetLanguage == "ja")
        #expect(model.lastErrorMessage == nil)
    }

    @Test(arguments: ["timer", "late", "unknown", "write"])
    func uncertainOutcomeStopsAndRetainsSelection(_ cause: String) async throws {
        defer { defaults.cleanup() }
        let (model, session) = try await start()
        if cause == "write" {
            session.setSendErrorProvider { command in
                if case .setTargetLanguage = command { return EngineProtocolError.unknownMessage }
                return nil
            }
        }
        model.setTargetLanguage("ja")
        if cause == "timer" || cause == "late" { clock.now = 15 }
        if cause == "timer" { timer.fire() }
        if cause == "late" { try await result(session, 1, "ready") }
        if cause == "unknown" { try await result(session, 1, "unknown") }
        #expect(!model.isSessionRunning)
        #expect(session.commands().last == .stop)
        #expect(!timer.hasPendingTimer)
        #expect(model.lastErrorMessage != nil)
        try await result(session, 1, "ready")
        #expect(model.targetLanguage == "en")
        #expect(store.load().targetLanguage == "en")
    }

    @Test(arguments: [true, false])
    func stopAndLockInvalidateSession(locked: Bool) async throws {
        defer { defaults.cleanup() }
        let (model, old) = try await start()
        model.setTargetLanguage("ja")
        if locked { model.handleSystemSafetyEvent(.screenLocked) } else { model.stopSession() }
        #expect(old.commands().last == (locked ? .lock : .stop))
        #expect(!timer.hasPendingTimer)
        model.startSession()
        let current = try #require(engine.sessions.last)
        try await ready(current)
        model.setTargetLanguage("ja")
        try await result(old, 2, "ready")
        #expect(model.targetLanguage == "en")
        try await result(current, 2, "ready")
        #expect(model.targetLanguage == "ja")
    }
}
