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

        // Ensure API key was NOT written anywhere into UserDefaults
        let defaultsDump = ephemeral.defaults.dictionaryRepresentation()
        for (_, value) in defaultsDump {
            #expect(!String(describing: value).contains("AIzaSy-test-key-never-in-defaults"))
        }

        // Reload in a fresh AppModel instance using the same stores
        let reloaded = AppModel(
            settingsStore: settingsStore,
            keychainStore: keychain,
            microphonePermissionProvider: mic,
            hotkeyController: FakeHotkeyController(),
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
}
