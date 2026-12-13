import AppKit
import Carbon.HIToolbox

@MainActor
final class HotkeyRecorderMonitor {
    private var monitor: Any?

    func start(
        onKeyDown: @escaping @MainActor (HotkeyBinding) -> Void,
        onModifiers: @escaping @MainActor ([String]) -> Void,
        onCancel: @escaping @MainActor () -> Void
    ) {
        stop()
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged]) { event in
            let modifiers = HotkeyBinding.carbonModifiers(from: event.modifierFlags)
            if event.type == .flagsChanged {
                MainActor.assumeIsolated { onModifiers(HotkeyBinding.modifierSymbols(from: modifiers)) }
                return event
            }
            guard !event.isARepeat else { return nil }
            let code = UInt32(event.keyCode)
            MainActor.assumeIsolated {
                if code == kVK_Escape && modifiers == 0 {
                    onCancel()
                } else {
                    onKeyDown(HotkeyBinding(keyCode: code, carbonModifiers: modifiers))
                }
            }
            return nil
        }
    }

    func stop() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
    }
}
