import Foundation

public protocol HotkeyControlling: AnyObject, Sendable {
    @MainActor func register(
        preset: HotkeyPreset,
        onPressed: @escaping @MainActor () -> Void,
        onReleased: @escaping @MainActor () -> Void
    ) -> Bool
    @MainActor func unregister()
}

public final class CarbonHotkeyController: HotkeyControlling, @unchecked Sendable {
    public init() {}

    @MainActor
    public func register(
        preset: HotkeyPreset,
        onPressed: @escaping @MainActor () -> Void,
        onReleased: @escaping @MainActor () -> Void
    ) -> Bool {
        false
    }

    @MainActor
    public func unregister() {}
}
