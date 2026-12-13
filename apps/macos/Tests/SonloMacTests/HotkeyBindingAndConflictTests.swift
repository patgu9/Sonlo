import AppKit
import Carbon.HIToolbox
import Testing
@testable import SonloMacCore

private struct SymbolicKeys: SymbolicHotKeyProviding {
    let entries: [SymbolicHotKeyEntry]
    func enabledSymbolicHotKeys() -> [SymbolicHotKeyEntry] { entries }
}

struct HotkeyBindingAndConflictTests {
    private func chord(_ code: Int, _ modifiers: Int = 0) -> HotkeyBinding {
        HotkeyBinding(keyCode: UInt32(code), carbonModifiers: UInt32(modifiers))
    }

    @Test func canonicalizesFlagsAndDecodedBindings() throws {
        let binding = chord(kVK_ANSI_K, 0x21B00)
        #expect(binding.carbonModifiers == 0x1B00)
        #expect(binding.keycapSymbols == ["⌃", "⌥", "⇧", "⌘", "K"])
        #expect(binding.displayName == "⌃ ⌥ ⇧ ⌘ K")
        #expect(HotkeyBinding.carbonModifiers(from: [.control, .shift, .capsLock, .function]) == 0x1200)
        let encoded = Data(#"{"keyCode":40,"carbonModifiers":135680}"#.utf8)
        let decoded = try JSONDecoder().decode(HotkeyBinding.self, from: encoded)
        #expect(decoded == chord(kVK_ANSI_K, controlKey | shiftKey))
        for preset in HotkeyPreset.allCases {
            #expect(preset.binding.matchedPreset == preset)
            #expect(preset.binding.displayName == preset.displayName)
            #expect(preset.binding.keycapSymbols == preset.keycapSymbols)
        }
    }

    @Test func rejectsBareTypingAndModifiersButAllowsFunctionKeys() {
        for code in [kVK_ANSI_A, kVK_Escape, kVK_LeftArrow, kVK_Space] {
            #expect(!chord(code).isValidForPushToTalk)
        }
        for code in [kVK_Command, kVK_RightCommand, kVK_Control, kVK_RightControl, kVK_Shift,
                     kVK_RightShift, kVK_Option, kVK_RightOption, kVK_Function, kVK_CapsLock] {
            #expect(chord(code).isModifierOnlyKey)
            #expect(!chord(code, cmdKey).isValidForPushToTalk)
        }
        #expect(chord(kVK_ANSI_K, controlKey | shiftKey).isValidForPushToTalk)
        #expect(chord(kVK_Escape, optionKey).isValidForPushToTalk)
        let functions = [kVK_F1, kVK_F2, kVK_F3, kVK_F4, kVK_F5, kVK_F6, kVK_F7, kVK_F8,
                         kVK_F9, kVK_F10, kVK_F11, kVK_F12, kVK_F13, kVK_F14, kVK_F15,
                         kVK_F16, kVK_F17, kVK_F18, kVK_F19, kVK_F20]
        for (index, code) in functions.enumerated() {
            #expect(chord(code).isValidForPushToTalk)
            #expect(chord(code).keySymbol == "F\(index + 1)")
        }
        #expect(chord(kVK_LeftArrow).keySymbol == "←")
        #expect(chord(999).keySymbol == "Key 999")
        #expect(HotkeyKeyCatalog.keyCode(forMenuKeyEquivalent: ",") == UInt32(kVK_ANSI_Comma))
        #expect(HotkeyKeyCatalog.keyCode(forMenuKeyEquivalent: "Z") == UInt32(kVK_ANSI_Z))
    }

    @MainActor @Test func appAndReservedShortcutsTakePriorityOverSystemWarnings() {
        let checker = SystemHotkeyConflictChecker(symbolicHotKeyProvider: SymbolicKeys(entries: [
            .init(keyCode: UInt32(kVK_ANSI_Q), rawModifiers: 256, isEnabled: true),
        ]))
        for code in [kVK_ANSI_Comma, kVK_ANSI_Q, kVK_ANSI_W, kVK_ANSI_M, kVK_ANSI_Z,
                     kVK_ANSI_X, kVK_ANSI_C, kVK_ANSI_V, kVK_ANSI_A] {
            let conflict = checker.checkConflict(for: chord(code, cmdKey))
            #expect(conflict?.severity == .blocking)
            if case .appShortcut = conflict?.kind {} else { Issue.record("Missing menu conflict") }
        }
        for binding in [chord(kVK_Tab, cmdKey), chord(kVK_Tab, cmdKey | shiftKey),
                        chord(kVK_Escape, optionKey | cmdKey), chord(kVK_ANSI_Q, controlKey | cmdKey),
                        chord(kVK_ANSI_H, cmdKey), chord(kVK_ANSI_H, cmdKey | optionKey),
                        chord(kVK_ANSI_Q, cmdKey | shiftKey)] {
            let conflict = checker.checkConflict(for: binding)
            #expect(conflict?.severity == .blocking)
            if case .systemReserved = conflict?.kind {} else { Issue.record("Missing reserved conflict") }
        }
    }

    @MainActor @Test func symbolicKeysRespectFnAndEnabledState() {
        let checker = SystemHotkeyConflictChecker(symbolicHotKeyProvider: SymbolicKeys(entries: [
            .init(keyCode: UInt32(kVK_ANSI_C), rawModifiers: 0x20000, isEnabled: true),
            .init(keyCode: UInt32(kVK_ANSI_C), rawModifiers: 0x21000, isEnabled: true),
            .init(keyCode: UInt32(kVK_F5), rawModifiers: 0x20000, isEnabled: true),
            .init(keyCode: UInt32(kVK_Space), rawModifiers: 0x1000, isEnabled: true),
            .init(keyCode: UInt32(kVK_Space), rawModifiers: 0x800, isEnabled: false),
        ]))
        #expect(checker.checkConflict(for: chord(kVK_ANSI_C)) == nil)
        #expect(checker.checkConflict(for: chord(kVK_ANSI_C, controlKey)) == nil)
        #expect(checker.checkConflict(for: chord(kVK_F5))?.kind == .systemSymbolicHotKey(actionName: nil))
        #expect(checker.checkConflict(for: chord(kVK_F5, controlKey)) == nil)
        #expect(checker.checkConflict(for: chord(kVK_Space, optionKey)) == nil)
        let warning = checker.checkConflict(for: chord(kVK_Space, controlKey))
        #expect(warning?.severity == .warning)
        #expect(warning?.kind == .systemSymbolicHotKey(actionName: "切换输入法"))
    }
}
