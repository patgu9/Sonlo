import AppKit
import Carbon.HIToolbox

public protocol FnKeyUsageProviding: Sendable {
    func fnUsageType() -> Int?
}

public struct SystemFnKeyUsageProvider: FnKeyUsageProviding {
    public init() {}
    public func fnUsageType() -> Int? {
        UserDefaults(suiteName: "com.apple.HIToolbox")?.object(forKey: "AppleFnUsageType") as? Int
    }
}

public protocol SymbolicHotKeyProviding: Sendable {
    func enabledSymbolicHotKeys() -> [SymbolicHotKeyEntry]
}

public struct SystemSymbolicHotKeyProvider: SymbolicHotKeyProviding {
    public init() {}

    public func enabledSymbolicHotKeys() -> [SymbolicHotKeyEntry] {
        var array: Unmanaged<CFArray>?
        guard CopySymbolicHotKeys(&array) == noErr,
              let entries = array?.takeRetainedValue() as? [[String: Any]] else { return [] }
        return entries.compactMap { entry in
            guard entry[kHISymbolicHotKeyEnabled as String] as? Bool == true,
                  let code = entry[kHISymbolicHotKeyCode as String] as? NSNumber,
                  let modifiers = entry[kHISymbolicHotKeyModifiers as String] as? NSNumber else { return nil }
            return SymbolicHotKeyEntry(keyCode: code.uint32Value, rawModifiers: modifiers.uint32Value, isEnabled: true)
        }
    }
}

public protocol HotkeyConflictChecking: Sendable {
    @MainActor func checkConflict(for binding: HotkeyBinding) -> HotkeyConflict?
}

public struct SystemHotkeyConflictChecker: HotkeyConflictChecking {
    private let symbolicHotKeyProvider: any SymbolicHotKeyProviding

    private let fnKeyUsageProvider: any FnKeyUsageProviding

    public init(
        symbolicHotKeyProvider: any SymbolicHotKeyProviding = SystemSymbolicHotKeyProvider(),
        fnKeyUsageProvider: any FnKeyUsageProviding = SystemFnKeyUsageProvider()
    ) {
        self.fnKeyUsageProvider = fnKeyUsageProvider
        self.symbolicHotKeyProvider = symbolicHotKeyProvider
    }

    private static func chord(_ code: Int, _ modifiers: Int) -> HotkeyBinding {
        HotkeyBinding(keyCode: UInt32(code), carbonModifiers: UInt32(modifiers))
    }

    private static let menuFallback = [
        chord(kVK_ANSI_Comma, cmdKey): "设置", chord(kVK_ANSI_Q, cmdKey): "退出 Sonlo",
        chord(kVK_ANSI_W, cmdKey): "关闭窗口", chord(kVK_ANSI_M, cmdKey): "最小化",
        chord(kVK_ANSI_Z, cmdKey): "撤销", chord(kVK_ANSI_Z, shiftKey | cmdKey): "重做",
        chord(kVK_ANSI_X, cmdKey): "剪切", chord(kVK_ANSI_C, cmdKey): "拷贝",
        chord(kVK_ANSI_V, cmdKey): "粘贴", chord(kVK_ANSI_A, cmdKey): "全选",
    ]

    private static let reserved = [
        chord(kVK_Tab, cmdKey): "切换应用", chord(kVK_Tab, shiftKey | cmdKey): "反向切换应用",
        chord(kVK_Escape, optionKey | cmdKey): "强制退出应用", chord(kVK_ANSI_Q, controlKey | cmdKey): "锁定屏幕",
        chord(kVK_ANSI_H, cmdKey): "隐藏当前应用", chord(kVK_ANSI_H, optionKey | cmdKey): "隐藏其他应用",
        chord(kVK_ANSI_Q, shiftKey | cmdKey): "退出登录",
    ]

    private static let symbolicNames = [
        chord(kVK_Space, controlKey): "切换输入法", chord(kVK_Space, controlKey | optionKey): "切换下一个输入法",
        chord(kVK_Space, cmdKey): "聚焦搜索", chord(kVK_Space, optionKey | cmdKey): "访达搜索窗口",
        chord(kVK_Space, controlKey | cmdKey): "表情与符号", chord(kVK_ANSI_3, shiftKey | cmdKey): "全屏截屏",
        chord(kVK_ANSI_4, shiftKey | cmdKey): "区域截屏", chord(kVK_ANSI_5, shiftKey | cmdKey): "截屏与录屏",
        chord(kVK_UpArrow, controlKey): "调度中心", chord(kVK_DownArrow, controlKey): "应用程序窗口",
        chord(kVK_LeftArrow, controlKey): "切换桌面空间", chord(kVK_RightArrow, controlKey): "切换桌面空间",
    ]

    @MainActor
    private func menuShortcuts(in menu: NSMenu?) -> [AppMenuShortcutEntry] {
        var result: [AppMenuShortcutEntry] = []
        for item in menu?.items ?? [] {
            if let submenu = item.submenu { result += menuShortcuts(in: submenu) }
            guard let code = HotkeyKeyCatalog.keyCode(forMenuKeyEquivalent: item.keyEquivalent) else { continue }
            var flags = item.keyEquivalentModifierMask
            if item.keyEquivalent.first?.isUppercase == true { flags.insert(.shift) }
            let binding = HotkeyBinding(keyCode: code, carbonModifiers: HotkeyBinding.carbonModifiers(from: flags))
            result.append(AppMenuShortcutEntry(title: item.title, binding: binding))
        }
        return result
    }

    @MainActor public func checkConflict(for binding: HotkeyBinding) -> HotkeyConflict? {
        if binding.isFnKey {
            let action: String
            switch fnKeyUsageProvider.fnUsageType() {
            case 1: action = "切换输入法"
            case 2: action = "显示表情与符号"
            case 3: action = "开始听写"
            default: return nil
            }
            return HotkeyConflict(kind: .fnSystemAction(actionName: action), severity: .warning,
                                  message: "系统设置已将 Fn 键用于“\(action)”，请在系统设置 → 键盘中将其设为“不执行任何操作”，或改用其他快捷键。")
        }
        let item = menuShortcuts(in: NSApp?.mainMenu).first { $0.binding == binding }
        if let title = item?.title ?? Self.menuFallback[binding] {
            return HotkeyConflict(kind: .appShortcut(menuTitle: title), severity: .blocking,
                                  message: "Sonlo 已用此快捷键执行“\(title)”，请换一组按键。")
        }
        if let action = Self.reserved[binding] {
            return HotkeyConflict(kind: .systemReserved(actionName: action), severity: .blocking,
                                  message: "macOS 已保留此快捷键用于“\(action)”，请换一组按键。")
        }
        // macOS adds Fn to function keys automatically. On other keys Fn distinguishes a separate chord.
        let mask = HotkeyBinding.supportedCarbonModifiersMask | (binding.isFunctionKey ? 0 : UInt32(kEventKeyModifierFnMask))
        guard symbolicHotKeyProvider.enabledSymbolicHotKeys().contains(where: {
            $0.isEnabled && $0.keyCode == binding.keyCode && ($0.rawModifiers & mask) == binding.carbonModifiers
        }) else { return nil }
        let name = Self.symbolicNames[binding]
        let action = name.map { "“\($0)”" } ?? "系统快捷键"
        return HotkeyConflict(kind: .systemSymbolicHotKey(actionName: name), severity: .warning,
                              message: "此组合可能与 macOS 的\(action)冲突，按住说话可能无法触发。")
    }
}
