import AppKit
import Carbon.HIToolbox

@MainActor
final class HotkeyRecorderMonitor {
    weak var field: NSView?
    weak var warningActions: NSView?

    private var monitor: Any?
    private var pendingFnSoloPress = false

    func start(
        onKeyDown: @escaping @MainActor (HotkeyBinding) -> Void,
        onModifiers: @escaping @MainActor ([String]) -> Void,
        onCancel: @escaping @MainActor () -> Void
    ) {
        stop()
        let mask: NSEvent.EventTypeMask = [.keyDown, .flagsChanged, .leftMouseDown, .rightMouseDown, .otherMouseDown]
        monitor = NSEvent.addLocalMonitorForEvents(matching: mask) { [weak self] event in
            if event.type != .keyDown && event.type != .flagsChanged {
                MainActor.assumeIsolated {
                    guard let self, !(event.window is MeetingPromptPanel) else { return }
                    let inside = [self.field, self.warningActions].compactMap { $0 }.contains { view in
                        let point = view.convert(event.locationInWindow, from: nil)
                        return view.window === event.window && view.bounds.contains(point) && view.visibleRect.contains(point)
                    }
                    if !inside { onCancel() }
                }
                return event
            }
            MainActor.assumeIsolated {
                guard let self else { return }
                let modifiers = HotkeyBinding.carbonModifiers(from: event.modifierFlags)
                let code = UInt32(event.keyCode)
                let wasPending = self.pendingFnSoloPress
                self.pendingFnSoloPress = false
                if event.type == .flagsChanged {
                    if code == kVK_Function && modifiers == 0 && event.modifierFlags.contains(.function) {
                        self.pendingFnSoloPress = true
                        onModifiers(["Fn"])
                    } else if code == kVK_Function && modifiers == 0 && wasPending {
                        onKeyDown(.fn)
                    } else {
                        onModifiers(HotkeyBinding.modifierSymbols(from: modifiers))
                    }
                    return
                }
                guard !event.isARepeat else { return }
                if code == kVK_Escape && modifiers == 0 {
                    onCancel()
                } else {
                    onKeyDown(HotkeyBinding(keyCode: code, carbonModifiers: modifiers))
                }
            }
            return event.type == .flagsChanged ? event : nil
        }
    }

    func stop() {
        pendingFnSoloPress = false
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
    }
}
