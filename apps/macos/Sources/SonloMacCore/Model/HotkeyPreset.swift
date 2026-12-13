import Foundation

public enum HotkeyPreset: String, CaseIterable, Codable, Identifiable, Sendable {
    case optionSpace
    case controlSpace
    case optionCommandSpace
    case f5

    public var id: String { rawValue }

    public var keyCode: UInt32 {
        0
    }

    public var carbonModifiers: UInt32 {
        0
    }

    public var keycapSymbols: [String] {
        []
    }

    public var displayName: String {
        ""
    }
}
