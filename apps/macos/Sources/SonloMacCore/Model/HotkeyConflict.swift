public enum HotkeyConflictSeverity: String, Equatable, Sendable {
    case blocking, warning
}

public enum HotkeyConflictKind: Equatable, Sendable {
    case appShortcut(menuTitle: String)
    case systemReserved(actionName: String)
    case systemSymbolicHotKey(actionName: String?)
    case fnSystemAction(actionName: String)
    case permissionRequired
    case registrationFailed(osStatus: Int32)
}

public struct HotkeyConflict: Equatable, Sendable {
    public let kind: HotkeyConflictKind
    public let severity: HotkeyConflictSeverity
    public let message: String

    public static let permissionRequired = Self(kind: .permissionRequired, severity: .blocking,
        message: "使用 Fn 作为全局快捷键需要开启「辅助功能」权限，或录制其他组合键。")

    public static func registrationFailed(osStatus: Int32) -> Self {
        Self(kind: .registrationFailed(osStatus: osStatus), severity: .blocking, message: "无法注册快捷键（错误 \(osStatus)），请检查其他应用是否占用或更换组合键。")
    }
}

public struct SymbolicHotKeyEntry: Equatable, Sendable {
    public let keyCode: UInt32
    public let rawModifiers: UInt32
    public let isEnabled: Bool
}

public struct AppMenuShortcutEntry: Equatable, Sendable {
    public let title: String
    public let binding: HotkeyBinding
}

public enum HotkeyRecordingStatus: Equatable, Sendable {
    case idle
    case listening(liveModifierSymbols: [String])
    case validationError(message: String)
    case blockingConflict(candidate: HotkeyBinding, conflict: HotkeyConflict)
    case pendingWarningConfirmation(candidate: HotkeyBinding, conflict: HotkeyConflict)
}
