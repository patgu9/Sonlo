import Foundation
import Testing
@testable import SonloMacCore

@Suite("Settings Persistence & Secret Isolation")
struct SettingsPersistenceTests {
    @MainActor
    @Test func nonSecretSettingsPersistAcrossRestartsAndNeverStoreAPIKeyInDefaults() {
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
        #expect(first.hotkeyPreset == .optionSpace)
        #expect(first.hasAPIKey == false)

        first.setTargetLanguage("ja")
        first.setSelectedInputDevice("USB Studio Mic")
        first.setMonitorSpeakers(true)
        first.setHotkeyPreset(.controlSpace)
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
        #expect(reloaded.hotkeyPreset == .controlSpace)
        #expect(reloaded.hasAPIKey == true)

        reloaded.deleteAPIKey()
        #expect(reloaded.hasAPIKey == false)
        #expect((try? keychain.loadAPIKey()) == nil)
    }

    @MainActor
    @Test func selectedInputDevicePreservesExactNameThroughReloadAndSessionStartAndClearsBlank() throws {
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

        first.setSelectedInputDevice("USB Mic ")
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
        let exactConfig = try #require(reloadedEngine.snapshotState().configs.last)
        #expect(exactConfig.inputDevice == "USB Mic ")
        reloaded.stopSession()

        reloaded.setSelectedInputDevice("   \t\n  ")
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
        #expect(defaultConfig.inputDevice == nil)
        afterBlankReload.stopSession()

        afterBlankReload.setSelectedInputDevice(" USB Mic ")
        #expect(afterBlankReload.selectedInputDeviceName == " USB Mic ")
        afterBlankReload.setSelectedInputDevice("")
        #expect(afterBlankReload.selectedInputDeviceName == nil)
        #expect(settingsStore.load().selectedInputDeviceName == nil)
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
        defaults.set("controlSpace", forKey: legacy)
        #expect(store.load().hotkeyBinding == HotkeyPreset.controlSpace.binding)
        defaults.set(Data("broken".utf8), forKey: custom)
        #expect(store.load().hotkeyBinding == HotkeyPreset.controlSpace.binding)
        defaults.set(try JSONEncoder().encode(HotkeyBinding(keyCode: 0, carbonModifiers: 0)), forKey: custom)
        #expect(store.load().hotkeyBinding == HotkeyPreset.controlSpace.binding)
        let binding = HotkeyBinding(keyCode: 40, carbonModifiers: 0x1200)
        store.save(PersistedSettings(hotkeyBinding: binding))
        #expect(defaults.object(forKey: legacy) == nil)
        #expect(defaults.data(forKey: custom) != nil)
        defaults.set("f5", forKey: legacy)
        #expect(store.load().hotkeyBinding == binding)
        #expect(store.load().hotkeyPreset == nil)
        defaults.set(try JSONEncoder().encode(HotkeyPreset.optionCommandSpace.binding), forKey: custom)
        let restored = store.load()
        #expect(restored.hotkeyPreset == .optionCommandSpace)
        store.save(restored)
        #expect(defaults.object(forKey: custom) == nil)
        #expect(defaults.string(forKey: legacy) == "optionCommandSpace")
    }
}
