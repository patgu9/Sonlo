import Carbon.HIToolbox
import Foundation

public enum InputDeviceSelection: Codable, Equatable, Sendable {
    case systemDefault
    case fixed(uid: String, name: String)
    case legacy(name: String)
    case ambiguous(name: String)

    var name: String? {
        switch self {
        case .systemDefault: nil
        case let .fixed(_, name), let .legacy(name), let .ambiguous(name): name
        }
    }

    var uid: String? {
        if case let .fixed(uid, _) = self { return uid }
        return nil
    }

    // Swift String equality normalizes Unicode. HAL identities are opaque.
    static func tag(for uid: String) -> String {
        "uid:" + Data(uid.utf8).base64EncodedString()
    }

    var tag: String {
        switch self {
        case .systemDefault: ""
        case let .fixed(uid, _): Self.tag(for: uid)
        case .legacy: "legacy"
        case .ambiguous: "ambiguous"
        }
    }

    public static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.tag == rhs.tag && lhs.name.map { Data($0.utf8) } == rhs.name.map { Data($0.utf8) }
    }
}

public struct PersistedSettings: Equatable, Sendable {
    var meetingPreferences: [String: MeetingPreference] = [:]
    public var selectedVoiceSource: VoiceSourceSelection = .defaultVoice
    public var personalVoiceTier: PersonalVoiceStepTier = .defaultTier
    public var geminiVoice: GeminiVoice?
    public var enabledModels: Set<TranslationModel>
    public var backupModel: TranslationModel?
    public var defaultModel: TranslationModel?
    public var targetLanguage: String
    public var inputDeviceSelection: InputDeviceSelection
    public var selectedInputDeviceName: String? { inputDeviceSelection.name }
    public var allowOfflinePassthrough = false
    public var monitorSpeakers: Bool
    public var hotkeyBinding: HotkeyBinding
    public var hideHUDWhenIdle: Bool
    public var meetingPromptEnabled: Bool

    public init(
        targetLanguage: String = LanguageCatalog.defaultCode,
        inputDeviceSelection: InputDeviceSelection = .systemDefault,
        monitorSpeakers: Bool = false,
        hotkeyBinding: HotkeyBinding = .defaultBinding,
        hideHUDWhenIdle: Bool = false,
        meetingPromptEnabled: Bool = false,
        enabledModels: Set<TranslationModel> = [],
        defaultModel: TranslationModel? = nil,
        backupModel: TranslationModel? = nil
    ) {
        self.enabledModels = enabledModels
        self.defaultModel = defaultModel.flatMap { enabledModels.contains($0) ? $0 : nil }
            ?? TranslationModel.allCases.first(where: enabledModels.contains)
        if let backupModel, enabledModels.contains(backupModel), backupModel != self.defaultModel {
            self.backupModel = backupModel
        }
        self.targetLanguage = targetLanguage
        self.inputDeviceSelection = inputDeviceSelection
        self.monitorSpeakers = monitorSpeakers
        self.hotkeyBinding = hotkeyBinding
        self.hideHUDWhenIdle = hideHUDWhenIdle
        self.meetingPromptEnabled = meetingPromptEnabled
    }
}

public protocol SettingsStoring: Sendable {
    func load() -> PersistedSettings
    func save(_ settings: PersistedSettings)
}

protocol MeetingPreferenceStoring {
    func saveMeetingPreferences(_ preferences: [String: MeetingPreference])
}

public final class UserDefaultsSettingsStore: SettingsStoring, MeetingPreferenceStoring, @unchecked Sendable {
    private enum Keys {
        static let meetingPreferences = "sonlo.settings.meetingPreferences"
        static let geminiVoice = "sonlo.settings.geminiVoice"
        static let voices = "sonlo.settings.voices"
        static let enabledModels = "sonlo.settings.enabledModels"
        static let backupModel = "sonlo.settings.backupModel"
        static let defaultModel = "sonlo.settings.defaultModel"
        static let targetLanguage = "sonlo.settings.targetLanguage"
        static let inputDeviceSelection = "sonlo.settings.inputDeviceSelection"
        static let selectedInputDeviceName = "sonlo.settings.selectedInputDeviceName"
        static let allowOfflinePassthrough = "sonlo.settings.allowOfflinePassthrough"
        static let monitorSpeakers = "sonlo.settings.monitorSpeakers"
        static let customHotkey = "sonlo.settings.customHotkey"
        static let legacyHotkeyPreset = "sonlo.settings.hotkeyPreset"
        static let hideHUDWhenIdle = "sonlo.settings.hideHUDWhenIdle"
        static let meetingPromptEnabled = "sonlo.settings.meetingPromptEnabled"
    }

    private let userDefaults: UserDefaults

    public init(userDefaults: UserDefaults = .standard) {
        self.userDefaults = userDefaults
    }

    private func loadMicrophone() -> InputDeviceSelection {
        if let stored = userDefaults.object(forKey: Keys.inputDeviceSelection) {
            guard let data = stored as? Data,
                  let choice = try? JSONDecoder().decode(InputDeviceSelection.self, from: data)
            else { return .ambiguous(name: "麦克风设置损坏") }
            return choice
        }
        guard let name = userDefaults.string(forKey: Keys.selectedInputDeviceName), !name.isEmpty else {
            return .systemDefault
        }
        return .legacy(name: name)
    }

    public func load() -> PersistedSettings {
        let rawLanguage = userDefaults.string(forKey: Keys.targetLanguage) ?? LanguageCatalog.defaultCode
        let targetLanguage = LanguageCatalog.normalize(rawLanguage) ?? LanguageCatalog.defaultCode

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
        let meetingPromptEnabled = userDefaults.bool(forKey: Keys.meetingPromptEnabled)

        let savedModel = userDefaults.string(forKey: Keys.defaultModel).flatMap(TranslationModel.init(rawValue:))
        var settings = PersistedSettings(
            targetLanguage: targetLanguage,
            inputDeviceSelection: loadMicrophone(),
            monitorSpeakers: monitorSpeakers,
            hotkeyBinding: binding,
            hideHUDWhenIdle: hideHUDWhenIdle,
            meetingPromptEnabled: meetingPromptEnabled,
            enabledModels: Set((userDefaults.stringArray(forKey: Keys.enabledModels) ?? [])
                .compactMap(TranslationModel.init(rawValue:))),
            defaultModel: savedModel,
            backupModel: userDefaults.string(forKey: Keys.backupModel).flatMap(TranslationModel.init(rawValue:))
        )
        if settings.backupModel == nil, userDefaults.object(forKey: Keys.backupModel) != nil {
            userDefaults.removeObject(forKey: Keys.backupModel)
        }
        if let value = userDefaults.object(forKey: Keys.allowOfflinePassthrough) as? NSNumber,
           CFGetTypeID(value) == CFBooleanGetTypeID() {
            settings.allowOfflinePassthrough = value.boolValue
        }
        if let stored = userDefaults.object(forKey: Keys.geminiVoice) {
            settings.geminiVoice = (stored as? String).flatMap(GeminiVoice.init)
        } else {
            if let savedModel, settings.enabledModels.contains(savedModel),
               let name = userDefaults.dictionary(forKey: Keys.voices)?[savedModel.rawValue] as? String {
                settings.geminiVoice = GeminiVoice(name)
            }
            userDefaults.set(settings.geminiVoice?.name ?? "", forKey: Keys.geminiVoice)
        }
        settings.meetingPreferences = loadMeetingPreferences()
        return settings
    }

    private func loadMeetingPreferences() -> [String: MeetingPreference] {
        var records: [String: MeetingPreference] = [:]
        var seen = Set<String>()
        for (rawID, value) in userDefaults.dictionary(forKey: Keys.meetingPreferences) ?? [:] {
            guard let id = MeetingPreference.canonicalID(rawID) else { continue }
            guard seen.insert(id).inserted else {
                records.removeValue(forKey: id)
                continue
            }
            guard let fields = value as? [String: Any],
                  let code = fields["targetLanguage"] as? String,
                  let language = LanguageCatalog.normalize(code),
                  fields["voiceName"] == nil || fields["voiceName"] is String else { continue }
            records[id] = MeetingPreference(targetLanguage: language, voiceName: fields["voiceName"] as? String)
        }
        return records
    }

    func saveMeetingPreferences(_ preferences: [String: MeetingPreference]) {
        if preferences.isEmpty {
            userDefaults.removeObject(forKey: Keys.meetingPreferences)
        } else {
            let records = preferences.mapValues { preference in
                var fields = ["targetLanguage": preference.targetLanguage]
                fields["voiceName"] = preference.voiceName
                return fields
            }
            userDefaults.set(records, forKey: Keys.meetingPreferences)
        }
    }

    public func save(_ settings: PersistedSettings) {
        userDefaults.set(settings.geminiVoice?.name ?? "", forKey: Keys.geminiVoice)
        let enabled = TranslationModel.allCases.filter(settings.enabledModels.contains)
        userDefaults.set(enabled.map(\.rawValue), forKey: Keys.enabledModels)
        userDefaults.set(settings.backupModel?.rawValue, forKey: Keys.backupModel)
        userDefaults.set(settings.defaultModel?.rawValue, forKey: Keys.defaultModel)
        let normalizedLanguage = LanguageCatalog.normalize(settings.targetLanguage) ?? LanguageCatalog.defaultCode
        userDefaults.set(normalizedLanguage, forKey: Keys.targetLanguage)

        if let data = try? JSONEncoder().encode(settings.inputDeviceSelection) {
            userDefaults.set(data, forKey: Keys.inputDeviceSelection)
        }

        userDefaults.set(settings.allowOfflinePassthrough, forKey: Keys.allowOfflinePassthrough)
        userDefaults.set(settings.monitorSpeakers, forKey: Keys.monitorSpeakers)
        if let data = try? JSONEncoder().encode(settings.hotkeyBinding) {
            userDefaults.set(data, forKey: Keys.customHotkey)
            userDefaults.removeObject(forKey: Keys.legacyHotkeyPreset)
        }
        userDefaults.set(settings.hideHUDWhenIdle, forKey: Keys.hideHUDWhenIdle)
        userDefaults.set(settings.meetingPromptEnabled, forKey: Keys.meetingPromptEnabled)
    }
}
