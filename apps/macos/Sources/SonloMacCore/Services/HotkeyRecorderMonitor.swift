import AppKit

@MainActor
final class HotkeyRecorderMonitor {
    func start(
        onKeyDown: @escaping (HotkeyBinding) -> Void,
        onModifiers: @escaping ([String]) -> Void,
        onCancel: @escaping () -> Void
    ) {}

    func stop() {}
}
