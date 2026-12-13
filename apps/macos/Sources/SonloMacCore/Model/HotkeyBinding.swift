import AppKit
import Carbon.HIToolbox

public struct HotkeyBinding: Equatable, Hashable, Codable, Sendable {
    public static let supportedCarbonModifiersMask = UInt32(cmdKey | shiftKey | optionKey | controlKey)
    public let keyCode: UInt32
    public let carbonModifiers: UInt32

    public init(keyCode: UInt32, carbonModifiers: UInt32) {
        self.keyCode = keyCode
        self.carbonModifiers = carbonModifiers
    }

    public var isModifierOnlyKey: Bool { false }
    public var isFunctionKey: Bool { false }
    public var isValidForPushToTalk: Bool { false }
    public var matchedPreset: HotkeyPreset? { nil }
    public var modifierSymbols: [String] { [] }
    public var keySymbol: String { "" }
    public var keycapSymbols: [String] { [] }
    public var compactHint: String { "" }
    public var displayName: String { "" }
    public static func carbonModifiers(from flags: NSEvent.ModifierFlags) -> UInt32 { 0 }
    public static func modifierSymbols(from carbonModifiers: UInt32) -> [String] { [] }
}
