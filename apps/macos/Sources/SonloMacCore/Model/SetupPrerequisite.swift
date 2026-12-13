import Foundation

public enum SetupPrerequisite: String, CaseIterable, Identifiable, Equatable, Sendable {
    case microphonePermission
    case apiKey
    case hotkey

    public var id: String { rawValue }

    public var targetSection: SettingsSection {
        switch self {
        case .microphonePermission:
            return .audio
        case .apiKey:
            return .apiKey
        case .hotkey:
            return .general
        }
    }

    public var title: String {
        switch self {
        case .microphonePermission:
            return "麦克风权限"
        case .apiKey:
            return "Gemini API 密钥"
        case .hotkey:
            return "按住说话快捷键"
        }
    }

    public var actionLabel: String {
        switch self {
        case .microphonePermission:
            return "去授权"
        case .apiKey:
            return "去配置"
        case .hotkey:
            return "去调整"
        }
    }

    public var symbolName: String {
        switch self {
        case .microphonePermission:
            return "mic.badge.plus"
        case .apiKey:
            return "key.fill"
        case .hotkey:
            return "keyboard"
        }
    }
}
