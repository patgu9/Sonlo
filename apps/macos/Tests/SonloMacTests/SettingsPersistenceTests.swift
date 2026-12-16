import Foundation
import Testing
@testable import SonloMacCore

@Suite("Settings Persistence & Secret Isolation")
struct SettingsPersistenceTests {
    @MainActor
    @Test func nonSecretSettingsPersistAcrossRestartsAndNeverStoreAPIKeyInDefaults() async {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let settingsStore = UserDefaultsSettingsStore(userDefaults: ephemeral.defaults)
        let keychain = InMemoryKeychainStore()
        let mic = FakeMicrophonePermissionProvider(state: .authorized)
        let hotkey = FakeHotkeyController()
        let engine = FakeEngineClient()

        let first = AppModel(
            settingsStore: settingsStore,
            keychainStore: keychain,
            microphonePermissionProvider: mic,
            hotkeyController: hotkey,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        #expect(first.targetLanguage == "en")
        #expect(first.selectedInputDeviceName == nil)
        #expect(first.monitorSpeakers == false)
        #expect(first.hotkeyBinding == .fn)
        #expect(first.hasAPIKey == false)

        first.setTargetLanguage("ja")
        await first.refreshDevices()
        first.selectMicrophone(uid: "mic-2")
        first.setMonitorSpeakers(true)
        first.setHotkeyBinding(HotkeyBinding(keyCode: 49, carbonModifiers: 0x1000))
        first.saveAPIKey("AIzaSy-test-key-never-in-defaults")

        #expect(first.hasAPIKey == true)

        let defaultsDump = ephemeral.defaults.dictionaryRepresentation()
        for (_, value) in defaultsDump {
            #expect(!String(describing: value).contains("AIzaSy-test-key-never-in-defaults"))
        }

        let reloaded = AppModel(
            settingsStore: settingsStore,
            keychainStore: keychain,
            microphonePermissionProvider: mic,
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: FakeEngineClient()
        )

        #expect(reloaded.targetLanguage == "ja")
        #expect(reloaded.selectedInputDeviceName == "USB Studio Mic")
        #expect(reloaded.monitorSpeakers == true)
        #expect(reloaded.hotkeyBinding == HotkeyBinding(keyCode: 49, carbonModifiers: 0x1000))
        #expect(reloaded.hasAPIKey == true)

        reloaded.deleteAPIKey()
        #expect(reloaded.hasAPIKey == false)
        #expect((try? keychain.loadAPIKey()) == nil)
    }

    @MainActor
    @Test func selectedInputDevicePreservesExactNameThroughReloadAndSessionStartAndResetsExplicitly() async throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let settingsStore = UserDefaultsSettingsStore(userDefaults: ephemeral.defaults)
        let keychain = InMemoryKeychainStore(initialKey: "test-key")
        let mic = FakeMicrophonePermissionProvider(state: .authorized)
        let engine = FakeEngineClient()
        let first = AppModel(
            settingsStore: settingsStore,
            keychainStore: keychain,
            microphonePermissionProvider: mic,
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine
        )

        let device = FfiAudioDevice(uid: " B ", name: "USB Mic ", isDefault: false, uidReliable: true)
        engine.showInputs([device])
        await first.refreshDevices()
        first.selectMicrophone(uid: " B ")
        #expect(first.selectedInputDeviceName == "USB Mic ")

        let reloadedEngine = FakeEngineClient()
        let reloaded = AppModel(
            settingsStore: settingsStore,
            keychainStore: keychain,
            microphonePermissionProvider: mic,
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: reloadedEngine
        )

        #expect(reloaded.selectedInputDeviceName == "USB Mic ")
        reloaded.startSession()
        #expect(reloadedEngine.snapshotState().configs.isEmpty)
        reloadedEngine.showInputs([device])
        await reloaded.refreshDevices()
        reloaded.startSession()
        let exactConfig = try #require(reloadedEngine.snapshotState().configs.last)
        #expect(exactConfig.inputDeviceUID == " B ")
        reloaded.stopSession()

        reloaded.selectMicrophone(uid: "   \t\n  ")
        #expect(reloaded.selectedInputDeviceName == "USB Mic ")
        reloaded.selectMicrophone(uid: nil)
        #expect(reloaded.selectedInputDeviceName == nil)

        let blankEngine = FakeEngineClient()
        let afterBlankReload = AppModel(
            settingsStore: settingsStore,
            keychainStore: keychain,
            microphonePermissionProvider: mic,
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: blankEngine
        )

        #expect(afterBlankReload.selectedInputDeviceName == nil)
        afterBlankReload.startSession()
        let defaultConfig = try #require(blankEngine.snapshotState().configs.last)
        #expect(defaultConfig.inputDeviceUID == nil)
        afterBlankReload.stopSession()

        blankEngine.showInputs([FfiAudioDevice(uid: "C", name: " USB Mic ", isDefault: true, uidReliable: true)])
        await afterBlankReload.refreshDevices()
        afterBlankReload.selectMicrophone(uid: "C")
        #expect(afterBlankReload.selectedInputDeviceName == " USB Mic ")
        afterBlankReload.selectMicrophone(uid: nil)
        #expect(afterBlankReload.selectedInputDeviceName == nil)
        #expect(settingsStore.load().selectedInputDeviceName == nil)
    }

    @MainActor
    @Test func microphoneUIDMigrationKeepsVoiceAndRequiresExplicitResolution() async throws {
        let suite = EphemeralUserDefaults()
        defer { suite.cleanup() }
        let defaults = suite.defaults
        let store = UserDefaultsSettingsStore(userDefaults: defaults)
        let engine = FakeEngineClient()
        let legacyKey = "sonlo.settings.selectedInputDeviceName"
        let selectionKey = "sonlo.settings.inputDeviceSelection"
        defaults.set(" USB ", forKey: legacyKey)
        defaults.set(["live-prompt"], forKey: "sonlo.settings.enabledModels")
        defaults.set("live-prompt", forKey: "sonlo.settings.defaultModel")
        defaults.set(["live-prompt": "Kore"], forKey: "sonlo.settings.voices")
        func launch() -> AppModel {
            AppModel(settingsStore: store, keychainStore: InMemoryKeychainStore(initialKey: "test"),
                     microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
                     hotkeyController: FakeHotkeyController(), hotkeyConflictChecker: FakeHotkeyConflictChecker(),
                     engineClient: engine)
        }
        let b = FfiAudioDevice(uid: " B ", name: " USB ", isDefault: false, uidReliable: true)
        let a = FfiAudioDevice(uid: "A", name: " USB ", isDefault: true, uidReliable: true)
        let model = launch()
        #expect(model.geminiVoice?.name == "Kore")
        engine.showInputs([FfiAudioDevice(uid: "A", name: "USB", isDefault: true, uidReliable: true)])
        await model.refreshDevices()
        #expect(store.load().inputDeviceSelection == .legacy(name: " USB "))
        #expect(MenuBarPresentation.make(from: model).microphoneRootTitle == "麦克风： USB （离线）")
        model.startSession()
        #expect(engine.snapshotState().configs.isEmpty)
        for invalid in [
            FfiAudioDevice(uid: " B ", name: " USB ", isDefault: true),
            FfiAudioDevice(uid: " ", name: " USB ", isDefault: true, uidReliable: true)
        ] {
            engine.showInputs([invalid])
            await model.refreshDevices()
            #expect(store.load().inputDeviceSelection == .legacy(name: " USB "))
            #expect(MenuBarPresentation.make(from: model).microphoneRootTitle == "麦克风： USB （不可固定）")
        }
        engine.showInputs([b])
        await model.refreshDevices()
        #expect(store.load().inputDeviceSelection == .fixed(uid: " B ", name: " USB "))
        #expect(store.load().geminiVoice?.name == "Kore")
        model.startSession()
        #expect(engine.snapshotState().configs.last?.inputDeviceUID == " B ")
        model.stopSession()
        model.setVoice(nil)
        model.selectMicrophone(uid: nil)
        #expect(defaults.string(forKey: legacyKey) == " USB ")
        #expect(launch().inputDeviceSelection == .systemDefault)
        #expect(launch().geminiVoice == nil)
        #expect(defaults.dictionary(forKey: "sonlo.settings.voices")?["live-prompt"] as? String == "Kore")

        defaults.removeObject(forKey: selectionKey)
        let missing = FfiAudioDevice(uid: "", name: " USB ", isDefault: true, uidReliable: false)
        let mixed = launch()
        engine.showInputs([missing, b])
        await mixed.refreshDevices()
        #expect(store.load().inputDeviceSelection == .ambiguous(name: " USB "))
        #expect(MenuBarPresentation.make(from: mixed).microphoneRootTitle == "麦克风： USB （请重新选择）")
        #expect(MenuBarMicrophoneOption.rows(for: mixed).last?.title == " USB （请重新选择）")
        mixed.startSession()
        #expect(engine.snapshotState().configs.count == 1)
        engine.showInputs([b])
        let restored = launch()
        await restored.refreshDevices()
        #expect(restored.inputDeviceSelection == .ambiguous(name: " USB "))
        #expect(MenuBarPresentation.make(from: restored).microphoneRootTitle == "麦克风： USB （请重新选择）")
        restored.startSession()
        #expect(engine.snapshotState().configs.count == 1)

        defaults.removeObject(forKey: selectionKey)
        let ambiguous = launch()
        engine.showInputs([a, b])
        await ambiguous.refreshDevices()
        #expect(store.load().inputDeviceSelection == .ambiguous(name: " USB "))
        engine.showInputs([b])
        let reloaded = launch()
        await reloaded.refreshDevices()
        #expect(reloaded.inputDeviceSelection == .ambiguous(name: " USB "))
        #expect(MenuBarPresentation.make(from: reloaded).microphoneRootTitle == "麦克风： USB （请重新选择）")
        reloaded.startSession()
        #expect(engine.snapshotState().configs.count == 1)
        reloaded.selectMicrophone(uid: " B ")
        reloaded.startSession()
        #expect(engine.snapshotState().configs.count == 2)
        reloaded.stopSession()
        for data in [Data([0xff]), try JSONEncoder().encode(InputDeviceSelection.fixed(uid: " ", name: " USB "))] {
            defaults.set(data, forKey: selectionKey)
            let damaged = launch()
            await damaged.refreshDevices()
            #expect(damaged.inputDeviceSelection != .systemDefault)
            damaged.startSession()
            #expect(engine.snapshotState().configs.count == 2)
            damaged.selectMicrophone(uid: nil)
            #expect(launch().inputDeviceSelection == .systemDefault)
        }
    }

    @MainActor
    @Test func hideHUDWhenIdleDefaultsFalseAndPersistsAcrossRestarts() {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }

        let settingsStore = UserDefaultsSettingsStore(userDefaults: ephemeral.defaults)
        let keychain = InMemoryKeychainStore(initialKey: "test-key")
        let mic = FakeMicrophonePermissionProvider(state: .authorized)

        let first = AppModel(
            settingsStore: settingsStore,
            keychainStore: keychain,
            microphonePermissionProvider: mic,
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: FakeEngineClient()
        )

        #expect(first.hideHUDWhenIdle == false)
        #expect(settingsStore.load().hideHUDWhenIdle == false)

        first.setHideHUDWhenIdle(true)
        #expect(first.hideHUDWhenIdle == true)
        #expect(ephemeral.defaults.bool(forKey: "sonlo.settings.hideHUDWhenIdle") == true)

        let reloaded = AppModel(
            settingsStore: settingsStore,
            keychainStore: keychain,
            microphonePermissionProvider: mic,
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: FakeEngineClient()
        )
        #expect(reloaded.hideHUDWhenIdle == true)

        reloaded.setHideHUDWhenIdle(false)
        #expect(reloaded.hideHUDWhenIdle == false)
        #expect(settingsStore.load().hideHUDWhenIdle == false)
    }
}

extension SettingsPersistenceTests {
    @MainActor @Test func customBindingMigratesAndFallsBackToLegacyPreset() throws {
        let ephemeral = EphemeralUserDefaults()
        defer { ephemeral.cleanup() }
        let defaults = ephemeral.defaults
        let store = UserDefaultsSettingsStore(userDefaults: defaults)
        let legacy = "sonlo.settings.hotkeyPreset"
        let custom = "sonlo.settings.customHotkey"
        #expect(store.load().hotkeyBinding == .fn)
        defaults.set("unknown", forKey: legacy)
        #expect(store.load().hotkeyBinding == .fn)
        for (raw, code, flags) in [("optionSpace", 49, 0x800), ("optionCommandSpace", 49, 0x900),
                                   ("f5", 96, 0), ("controlSpace", 49, 0x1000)] {
            defaults.set(raw, forKey: legacy)
            #expect(store.load().hotkeyBinding == HotkeyBinding(keyCode: UInt32(code), carbonModifiers: UInt32(flags)))
        }
        defaults.set(Data("broken".utf8), forKey: custom)
        #expect(store.load().hotkeyBinding == HotkeyBinding(keyCode: 49, carbonModifiers: 0x1000))
        defaults.set(try JSONEncoder().encode(HotkeyBinding(keyCode: 0, carbonModifiers: 0)), forKey: custom)
        #expect(store.load().hotkeyBinding == HotkeyBinding(keyCode: 49, carbonModifiers: 0x1000))
        let binding = HotkeyBinding(keyCode: 40, carbonModifiers: 0x1200)
        store.save(PersistedSettings(hotkeyBinding: binding))
        #expect(defaults.object(forKey: legacy) == nil)
        #expect(defaults.data(forKey: custom) != nil)
        defaults.set("f5", forKey: legacy)
        #expect(store.load().hotkeyBinding == binding)
        for value in [HotkeyBinding(keyCode: 49, carbonModifiers: 0x900), .fn] {
            defaults.set("f5", forKey: legacy)
            defaults.set(try JSONEncoder().encode(value), forKey: custom)
            let restored = store.load()
            #expect(restored.hotkeyBinding == value)
            store.save(restored)
            #expect(defaults.object(forKey: legacy) == nil)
            let data = try #require(defaults.data(forKey: custom))
            #expect(try JSONDecoder().decode(HotkeyBinding.self, from: data) == value)
        }
    }
}

extension SettingsPersistenceTests {
    /// [TC-MAC-707]
    @Test func personalVoice_selection_preservesPresetAndTier() throws {
        let suite = EphemeralUserDefaults()
        defer { suite.cleanup() }
        let store = UserDefaultsSettingsStore(userDefaults: suite.defaults)
        let kore = try #require(GeminiVoice("Kore"))
        suite.defaults.set("Kore", forKey: "sonlo.settings.geminiVoice")
        var value = store.load()
        #expect(value.selectedVoiceSource == .gemini(kore))
        #expect(value.personalVoiceTier.rawValue == 160)
        value.selectedVoiceSource = .personal(profileID: VoiceFixture.id, version: 1)
        value.personalVoiceTier = .steady200
        store.save(value)
        #expect(store.load().selectedVoiceSource == value.selectedVoiceSource)
        #expect(store.load().geminiVoice == kore)
        #expect(store.load().personalVoiceTier.rawValue == 200)
        value.selectedVoiceSource = .gemini(kore)
        store.save(value)
        #expect(store.load().selectedVoiceSource == .gemini(kore))
        value.selectedVoiceSource = .personal(profileID: VoiceFixture.id, version: 1)
        store.save(value)
        var missing = store.load()
        missing.reconcilePersonalVoices([])
        store.save(missing)
        #expect(store.load().selectedVoiceSource == .defaultVoice)
        #expect(store.load().geminiVoice == kore)
        #expect(store.load().personalVoiceProfileID == nil)
        store.save(value)
        suite.defaults.set("invalid", forKey: "sonlo.settings.personalVoiceProfileID")
        suite.defaults.set(201, forKey: "sonlo.settings.personalVoiceTier")
        #expect(store.load().selectedVoiceSource == .defaultVoice)
        #expect(store.load().personalVoiceTier == .lowLatency160)
        #expect(store.load().geminiVoice == kore)
        let domain = try #require(suite.defaults.persistentDomain(forName: suite.suiteName))
        #expect(domain.keys.allSatisfy { !$0.lowercased().contains("keysecret") && !$0.contains("profileKey") && !$0.contains("apiKey") })
    }
}
