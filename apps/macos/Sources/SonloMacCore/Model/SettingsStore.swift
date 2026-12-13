import Foundation

public struct PersistedSettings: Equatable, Sendable {
    public var targetLanguage: String
    public var selectedInputDeviceName: String?
    public var monitorSpeakers: Bool
    public var hotkeyBinding = HotkeyPreset.optionSpace.binding
    public var hotkeyPreset: HotkeyPreset? { hotkeyBinding.matchedPreset }
    public var hideHUDWhenIdle: Bool

    public init(
        targetLanguage: String = LanguageCatalog.defaultCode,
        selectedInputDeviceName: String? = nil,
        monitorSpeakers: Bool = false,
        hotkeyPreset: HotkeyPreset = .optionSpace,
        hotkeyBinding: HotkeyBinding? = nil,
        hideHUDWhenIdle: Bool = false
    ) {
        self.targetLanguage = targetLanguage
        self.selectedInputDeviceName = selectedInputDeviceName
        self.monitorSpeakers = monitorSpeakers
        self.hotkeyBinding = hotkeyBinding ?? hotkeyPreset.binding
        self.hideHUDWhenIdle = hideHUDWhenIdle
    }
}

public protocol SettingsStoring: Sendable {
    func load() -> PersistedSettings
    func save(_ settings: PersistedSettings)
}

public final class UserDefaultsSettingsStore: SettingsStoring, @unchecked Sendable {
    private enum Keys {
        static let targetLanguage = "sonlo.settings.targetLanguage"
        static let selectedInputDeviceName = "sonlo.settings.selectedInputDeviceName"
        static let monitorSpeakers = "sonlo.settings.monitorSpeakers"
        static let customHotkey = "sonlo.settings.customHotkey"
        static let hotkeyPreset = "sonlo.settings.hotkeyPreset"
        static let hideHUDWhenIdle = "sonlo.settings.hideHUDWhenIdle"
    }

    private let userDefaults: UserDefaults

    public init(userDefaults: UserDefaults = .standard) {
        self.userDefaults = userDefaults
    }

    public func load() -> PersistedSettings {
        let rawLanguage = userDefaults.string(forKey: Keys.targetLanguage) ?? LanguageCatalog.defaultCode
        let targetLanguage = LanguageCatalog.normalize(rawLanguage) ?? LanguageCatalog.defaultCode

        let rawMic = userDefaults.string(forKey: Keys.selectedInputDeviceName)
        let selectedInputDeviceName = (rawMic?.isEmpty == false) ? rawMic : nil

        let monitorSpeakers = userDefaults.bool(forKey: Keys.monitorSpeakers)

        let rawPreset = userDefaults.string(forKey: Keys.hotkeyPreset) ?? HotkeyPreset.optionSpace.rawValue
        let hotkeyPreset = HotkeyPreset(rawValue: rawPreset) ?? .optionSpace

        let custom = userDefaults.data(forKey: Keys.customHotkey).flatMap {
            try? JSONDecoder().decode(HotkeyBinding.self, from: $0)
        }
        let hideHUDWhenIdle = userDefaults.bool(forKey: Keys.hideHUDWhenIdle)

        return PersistedSettings(
            targetLanguage: targetLanguage,
            selectedInputDeviceName: selectedInputDeviceName,
            monitorSpeakers: monitorSpeakers,
            hotkeyPreset: hotkeyPreset,
            hotkeyBinding: custom?.isValidForPushToTalk == true ? custom : nil,
            hideHUDWhenIdle: hideHUDWhenIdle
        )
    }

    public func save(_ settings: PersistedSettings) {
        let normalizedLanguage = LanguageCatalog.normalize(settings.targetLanguage) ?? LanguageCatalog.defaultCode
        userDefaults.set(normalizedLanguage, forKey: Keys.targetLanguage)

        if let mic = settings.selectedInputDeviceName, !mic.isEmpty {
            userDefaults.set(mic, forKey: Keys.selectedInputDeviceName)
        } else {
            userDefaults.removeObject(forKey: Keys.selectedInputDeviceName)
        }

        userDefaults.set(settings.monitorSpeakers, forKey: Keys.monitorSpeakers)
        if let preset = settings.hotkeyPreset {
            userDefaults.set(preset.rawValue, forKey: Keys.hotkeyPreset)
            userDefaults.removeObject(forKey: Keys.customHotkey)
        } else if let data = try? JSONEncoder().encode(settings.hotkeyBinding) {
            userDefaults.set(data, forKey: Keys.customHotkey)
            userDefaults.removeObject(forKey: Keys.hotkeyPreset)
        }
        userDefaults.set(settings.hideHUDWhenIdle, forKey: Keys.hideHUDWhenIdle)
    }
}
