import AppKit
import Foundation

public enum SettingsSection: String, CaseIterable, Identifiable, Sendable {
    case general
    case audio
    case apiKey

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .general:
            return "通用"
        case .audio:
            return "音频"
        case .apiKey:
            return "API 密钥"
        }
    }

    public var symbolName: String {
        switch self {
        case .general:
            return "gearshape"
        case .audio:
            return "mic"
        case .apiKey:
            return "key.fill"
        }
    }

    public var toolbarItemIdentifier: NSToolbarItem.Identifier {
        NSToolbarItem.Identifier("sonlo.settings.\(rawValue)")
    }
}
