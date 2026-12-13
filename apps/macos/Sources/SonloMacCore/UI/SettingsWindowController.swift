import AppKit
import Foundation

@MainActor
public final class SettingsWindowController: NSObject {
    public private(set) var window: NSWindow?

    public init(
        model: AppModel,
        activateApplication: @escaping @MainActor () -> Void = {
            NSApp.activate(ignoringOtherApps: true)
        }
    ) {
        _ = (model, activateApplication)
        super.init()
    }

    @discardableResult
    public func openSettings(section: SettingsSection? = nil) -> NSWindow {
        _ = section
        return NSWindow()
    }
}
