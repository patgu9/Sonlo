import Carbon.HIToolbox
import Foundation

public enum HotkeyPreset: String, CaseIterable, Codable, Identifiable, Sendable {
    case optionSpace
    case controlSpace
    case optionCommandSpace
    case f5

    public var id: String { rawValue }

    public var keyCode: UInt32 {
        switch self {
        case .optionSpace, .controlSpace, .optionCommandSpace:
            return UInt32(kVK_Space)
        case .f5:
            return UInt32(kVK_F5)
        }
    }

    public var carbonModifiers: UInt32 {
        switch self {
        case .optionSpace:
            return UInt32(optionKey)
        case .controlSpace:
            return UInt32(controlKey)
        case .optionCommandSpace:
            return UInt32(optionKey | cmdKey)
        case .f5:
            return 0
        }
    }

    public var keycapSymbols: [String] {
        switch self {
        case .optionSpace:
            return ["⌥", "Space"]
        case .controlSpace:
            return ["⌃", "Space"]
        case .optionCommandSpace:
            return ["⌥", "⌘", "Space"]
        case .f5:
            return ["F5"]
        }
    }

    public var displayName: String {
        switch self {
        case .optionSpace:
            return "Option + 空格"
        case .controlSpace:
            return "Control + 空格"
        case .optionCommandSpace:
            return "Option + Command + 空格"
        case .f5:
            return "F5 功能键"
        }
    }

    public var compactHint: String {
        keycapSymbols.joined(separator: " ")
    }
}

extension HotkeyPreset {
    public var binding: HotkeyBinding { HotkeyBinding(keyCode: keyCode, carbonModifiers: carbonModifiers) }
    public init?(matching binding: HotkeyBinding) {
        guard let preset = Self.allCases.first(where: { $0.binding == binding }) else { return nil }
        self = preset
    }
}
