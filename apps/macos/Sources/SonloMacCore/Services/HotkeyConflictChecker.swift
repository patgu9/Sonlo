public protocol SymbolicHotKeyProviding: Sendable {
    func enabledSymbolicHotKeys() -> [SymbolicHotKeyEntry]
}

public struct SystemSymbolicHotKeyProvider: SymbolicHotKeyProviding {
    public init() {}
    public func enabledSymbolicHotKeys() -> [SymbolicHotKeyEntry] { [] }
}

public protocol HotkeyConflictChecking: Sendable {
    @MainActor func checkConflict(for binding: HotkeyBinding) -> HotkeyConflict?
}

public struct SystemHotkeyConflictChecker: HotkeyConflictChecking {
    public init(symbolicHotKeyProvider: any SymbolicHotKeyProviding = SystemSymbolicHotKeyProvider()) {}
    @MainActor public func checkConflict(for binding: HotkeyBinding) -> HotkeyConflict? { nil }
}
