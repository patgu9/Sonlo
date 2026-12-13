enum HotkeyKeyCatalog {
    static func symbol(for keyCode: UInt32) -> String { "" }
    static func keyCode(forMenuKeyEquivalent equivalent: String) -> UInt32? { nil }
}
