import Carbon.HIToolbox

enum HotkeyKeyCatalog {
    static let functionKeys = [
        kVK_F1, kVK_F2, kVK_F3, kVK_F4, kVK_F5, kVK_F6, kVK_F7, kVK_F8, kVK_F9, kVK_F10,
        kVK_F11, kVK_F12, kVK_F13, kVK_F14, kVK_F15, kVK_F16, kVK_F17, kVK_F18, kVK_F19, kVK_F20,
    ]

    private static let symbols: [Int: String] = {
        var keys = [
            kVK_Function: "Fn", kVK_Space: "Space", kVK_Return: "↩", kVK_Tab: "⇥", kVK_Delete: "⌫",
            kVK_ForwardDelete: "⌦", kVK_Escape: "⎋", kVK_LeftArrow: "←", kVK_RightArrow: "→",
            kVK_UpArrow: "↑", kVK_DownArrow: "↓", kVK_Home: "↖", kVK_End: "↘",
            kVK_PageUp: "⇞", kVK_PageDown: "⇟", kVK_ANSI_Minus: "-", kVK_ANSI_Equal: "=",
            kVK_ANSI_LeftBracket: "[", kVK_ANSI_RightBracket: "]", kVK_ANSI_Backslash: "\\",
            kVK_ANSI_Semicolon: ";", kVK_ANSI_Quote: "'", kVK_ANSI_Comma: ",", kVK_ANSI_Period: ".",
            kVK_ANSI_Slash: "/", kVK_ANSI_Grave: "`", kVK_ANSI_KeypadDecimal: "Num .",
            kVK_ANSI_KeypadMultiply: "Num ×", kVK_ANSI_KeypadPlus: "Num +", kVK_ANSI_KeypadClear: "Clear",
            kVK_ANSI_KeypadDivide: "Num ÷", kVK_ANSI_KeypadEnter: "Num ↩", kVK_ANSI_KeypadMinus: "Num −",
            kVK_ANSI_KeypadEquals: "Num =",
        ]
        let characters = [
            kVK_ANSI_A, kVK_ANSI_B, kVK_ANSI_C, kVK_ANSI_D, kVK_ANSI_E, kVK_ANSI_F, kVK_ANSI_G,
            kVK_ANSI_H, kVK_ANSI_I, kVK_ANSI_J, kVK_ANSI_K, kVK_ANSI_L, kVK_ANSI_M, kVK_ANSI_N,
            kVK_ANSI_O, kVK_ANSI_P, kVK_ANSI_Q, kVK_ANSI_R, kVK_ANSI_S, kVK_ANSI_T, kVK_ANSI_U,
            kVK_ANSI_V, kVK_ANSI_W, kVK_ANSI_X, kVK_ANSI_Y, kVK_ANSI_Z, kVK_ANSI_0, kVK_ANSI_1,
            kVK_ANSI_2, kVK_ANSI_3, kVK_ANSI_4, kVK_ANSI_5, kVK_ANSI_6, kVK_ANSI_7, kVK_ANSI_8, kVK_ANSI_9,
        ]
        for (code, symbol) in zip(characters, "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789") {
            keys[code] = String(symbol)
        }
        let keypad = [
            kVK_ANSI_Keypad0, kVK_ANSI_Keypad1, kVK_ANSI_Keypad2, kVK_ANSI_Keypad3, kVK_ANSI_Keypad4,
            kVK_ANSI_Keypad5, kVK_ANSI_Keypad6, kVK_ANSI_Keypad7, kVK_ANSI_Keypad8, kVK_ANSI_Keypad9,
        ]
        for (index, code) in keypad.enumerated() { keys[code] = "Num \(index)" }
        for (index, code) in functionKeys.enumerated() { keys[code] = "F\(index + 1)" }
        return keys
    }()

    static func symbol(for keyCode: UInt32) -> String {
        symbols[Int(keyCode)] ?? "Key \(keyCode)"
    }

    static func keyCode(forMenuKeyEquivalent equivalent: String) -> UInt32? {
        let special = [" ": kVK_Space, "\r": kVK_Return, "\t": kVK_Tab, "\u{1b}": kVK_Escape,
                       "\u{7f}": kVK_Delete, "\u{f700}": kVK_UpArrow, "\u{f701}": kVK_DownArrow,
                       "\u{f702}": kVK_LeftArrow, "\u{f703}": kVK_RightArrow]
        if let code = special[equivalent] { return UInt32(code) }
        guard equivalent.count == 1 else { return nil }
        if let scalar = equivalent.unicodeScalars.first, (0xF704...0xF717).contains(scalar.value) {
            return UInt32(functionKeys[Int(scalar.value - 0xF704)])
        }
        let symbol = equivalent.uppercased()
        return symbols.first { $0.value == symbol }.map { UInt32($0.key) }
    }
}
