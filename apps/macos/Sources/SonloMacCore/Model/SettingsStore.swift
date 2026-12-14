import Carbon.HIToolbox
import Foundation

public struct PersistedSettings: Equatable, Sendable {
    public var geminiVoice: GeminiVoice?
    public var enabledModels: Set<TranslationModel>
    public var defaultModel: TranslationModel?
    public var targetLanguage: String
    public var selectedInputDeviceName: String?
    public var monitorSpeakers: Bool
    public var hotkeyBinding: HotkeyBinding
    public var hideHUDWhenIdle: Bool

    public init(
        targetLanguage: String = LanguageCatalog.defaultCode,
        selectedInputDeviceName: String? = nil,
        monitorSpeakers: Bool = false,
        hotkeyBinding: HotkeyBinding = .defaultBinding,
        hideHUDWhenIdle: Bool = false,
        enabledModels: Set<TranslationModel> = [],
        defaultModel: TranslationModel? = nil
    ) {
        self.enabledModels = enabledModels
        self.defaultModel = defaultModel.flatMap { enabledModels.contains($0) ? $0 : nil }
            ?? TranslationModel.allCases.first(where: enabledModels.contains)
        self.targetLanguage = targetLanguage
        self.selectedInputDeviceName = selectedInputDeviceName
        self.monitorSpeakers = monitorSpeakers
        self.hotkeyBinding = hotkeyBinding
        self.hideHUDWhenIdle = hideHUDWhenIdle
    }
}

public protocol SettingsStoring: Sendable {
    func load() -> PersistedSettings
    func save(_ settings: PersistedSettings)
}

public final class UserDefaultsSettingsStore: SettingsStoring, @unchecked Sendable {
    private enum Keys {
        static let geminiVoice = "sonlo.settings.geminiVoice"
        static let voices = "sonlo.settings.voices"
        static let enabledModels = "sonlo.settings.enabledModels"
        static let defaultModel = "sonlo.settings.defaultModel"
        static let targetLanguage = "sonlo.settings.targetLanguage"
        static let selectedInputDeviceName = "sonlo.settings.selectedInputDeviceName"
        static let monitorSpeakers = "sonlo.settings.monitorSpeakers"
        static let customHotkey = "sonlo.settings.customHotkey"
        static let legacyHotkeyPreset = "sonlo.settings.hotkeyPreset"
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

        let binding: HotkeyBinding
        if let data = userDefaults.data(forKey: Keys.customHotkey),
           let custom = try? JSONDecoder().decode(HotkeyBinding.self, from: data),
           custom.isValidForPushToTalk {
            binding = custom
        } else {
            binding = switch userDefaults.string(forKey: Keys.legacyHotkeyPreset) {
            case "optionSpace": .init(keyCode: UInt32(kVK_Space), carbonModifiers: UInt32(optionKey))
            case "controlSpace": .init(keyCode: UInt32(kVK_Space), carbonModifiers: UInt32(controlKey))
            case "optionCommandSpace": .init(keyCode: UInt32(kVK_Space), carbonModifiers: UInt32(optionKey | cmdKey))
            case "f5": .init(keyCode: UInt32(kVK_F5), carbonModifiers: 0)
            default: .defaultBinding
            }
        }
        let hideHUDWhenIdle = userDefaults.bool(forKey: Keys.hideHUDWhenIdle)

        let savedModel = userDefaults.string(forKey: Keys.defaultModel).flatMap(TranslationModel.init(rawValue:))
        var settings = PersistedSettings(
            targetLanguage: targetLanguage,
            selectedInputDeviceName: selectedInputDeviceName,
            monitorSpeakers: monitorSpeakers,
            hotkeyBinding: binding,
            hideHUDWhenIdle: hideHUDWhenIdle,
            enabledModels: Set((userDefaults.stringArray(forKey: Keys.enabledModels) ?? [])
                .compactMap(TranslationModel.init(rawValue:))),
            defaultModel: savedModel
        )
        if let stored = userDefaults.object(forKey: Keys.geminiVoice) {
            settings.geminiVoice = (stored as? String).flatMap(GeminiVoice.init)
        } else {
            // An empty string records a completed import, including a reset to model defaults.
            if let savedModel, let name = userDefaults.dictionary(forKey: Keys.voices)?[savedModel.rawValue] as? String {
                settings.geminiVoice = GeminiVoice(name)
            }
            userDefaults.set(settings.geminiVoice?.name ?? "", forKey: Keys.geminiVoice)
        }
        return settings
    }

    public func save(_ settings: PersistedSettings) {
        userDefaults.set(settings.geminiVoice?.name ?? "", forKey: Keys.geminiVoice)
        let enabled = TranslationModel.allCases.filter(settings.enabledModels.contains)
        userDefaults.set(enabled.map(\.rawValue), forKey: Keys.enabledModels)
        userDefaults.set(settings.defaultModel?.rawValue, forKey: Keys.defaultModel)
        let normalizedLanguage = LanguageCatalog.normalize(settings.targetLanguage) ?? LanguageCatalog.defaultCode
        userDefaults.set(normalizedLanguage, forKey: Keys.targetLanguage)

        if let mic = settings.selectedInputDeviceName, !mic.isEmpty {
            userDefaults.set(mic, forKey: Keys.selectedInputDeviceName)
        } else {
            userDefaults.removeObject(forKey: Keys.selectedInputDeviceName)
        }

        userDefaults.set(settings.monitorSpeakers, forKey: Keys.monitorSpeakers)
        if let data = try? JSONEncoder().encode(settings.hotkeyBinding) {
            userDefaults.set(data, forKey: Keys.customHotkey)
            userDefaults.removeObject(forKey: Keys.legacyHotkeyPreset)
        }
        userDefaults.set(settings.hideHUDWhenIdle, forKey: Keys.hideHUDWhenIdle)
    }
}
