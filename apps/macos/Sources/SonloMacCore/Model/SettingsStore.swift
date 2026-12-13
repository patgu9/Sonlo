import Foundation

public struct PersistedSettings: Equatable, Sendable {
    public var targetLanguage: String
    public var selectedInputDeviceName: String?
    public var monitorSpeakers: Bool
    public var hotkeyPreset: HotkeyPreset

    public init(
        targetLanguage: String = LanguageCatalog.defaultCode,
        selectedInputDeviceName: String? = nil,
        monitorSpeakers: Bool = false,
        hotkeyPreset: HotkeyPreset = .optionSpace
    ) {
        self.targetLanguage = targetLanguage
        self.selectedInputDeviceName = selectedInputDeviceName
        self.monitorSpeakers = monitorSpeakers
        self.hotkeyPreset = hotkeyPreset
    }
}

public protocol SettingsStoring: Sendable {
    func load() -> PersistedSettings
    func save(_ settings: PersistedSettings)
}

public final class UserDefaultsSettingsStore: SettingsStoring, @unchecked Sendable {
    public init(userDefaults: UserDefaults = .standard) {}

    public func load() -> PersistedSettings {
        PersistedSettings()
    }

    public func save(_ settings: PersistedSettings) {}
}
