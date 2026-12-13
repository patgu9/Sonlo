import AppKit
import Carbon.HIToolbox

public struct HotkeyBinding: Equatable, Hashable, Codable, Sendable {
    public static let fn = HotkeyBinding(keyCode: UInt32(kVK_Function), carbonModifiers: 0)
    public static let defaultBinding = HotkeyPreset.optionSpace.binding
    public var isFnKey: Bool { false }

    public static let supportedCarbonModifiersMask = UInt32(cmdKey | shiftKey | optionKey | controlKey)
    public let keyCode: UInt32
    public let carbonModifiers: UInt32

    public init(keyCode: UInt32, carbonModifiers: UInt32) {
        self.keyCode = keyCode
        self.carbonModifiers = carbonModifiers & Self.supportedCarbonModifiersMask
    }

    public init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        try self.init(
            keyCode: values.decode(UInt32.self, forKey: .keyCode),
            carbonModifiers: values.decode(UInt32.self, forKey: .carbonModifiers)
        )
    }

    public var isModifierOnlyKey: Bool {
        switch Int(keyCode) {
        case kVK_Command, kVK_RightCommand, kVK_Shift, kVK_RightShift, kVK_Option, kVK_RightOption,
             kVK_Control, kVK_RightControl, kVK_CapsLock, kVK_Function:
            true
        default:
            false
        }
    }

    public var isFunctionKey: Bool { HotkeyKeyCatalog.functionKeys.contains(Int(keyCode)) }

    public var isValidForPushToTalk: Bool {
        !isModifierOnlyKey && (carbonModifiers != 0 || isFunctionKey)
    }

    public var matchedPreset: HotkeyPreset? { HotkeyPreset(matching: self) }
    public var modifierSymbols: [String] { Self.modifierSymbols(from: carbonModifiers) }
    public var keySymbol: String { HotkeyKeyCatalog.symbol(for: keyCode) }
    public var keycapSymbols: [String] { modifierSymbols + [keySymbol] }
    public var compactHint: String { keycapSymbols.joined(separator: " ") }
    public var displayName: String { matchedPreset?.displayName ?? compactHint }

    private static let modifiers: [(NSEvent.ModifierFlags, UInt32, String)] = [
        (.control, UInt32(controlKey), "⌃"), (.option, UInt32(optionKey), "⌥"),
        (.shift, UInt32(shiftKey), "⇧"), (.command, UInt32(cmdKey), "⌘"),
    ]

    public static func carbonModifiers(from flags: NSEvent.ModifierFlags) -> UInt32 {
        modifiers.reduce(0) { $0 | (flags.contains($1.0) ? $1.1 : 0) }
    }

    public static func modifierSymbols(from carbonModifiers: UInt32) -> [String] {
        modifiers.compactMap { carbonModifiers & $0.1 != 0 ? $0.2 : nil }
    }
}
