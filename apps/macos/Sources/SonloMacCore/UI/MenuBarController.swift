import AppKit
import Foundation

@MainActor
public final class MenuBarController: NSObject {
    public private(set) var statusItem: NSStatusItem?
    public let menu: NSMenu = NSMenu()

    public init(
        model: AppModel,
        onOpenSettings: @escaping @MainActor () -> Void,
        onQuit: @escaping @MainActor () -> Void = { NSApp.terminate(nil) }
    ) {
        _ = (model, onOpenSettings, onQuit)
        super.init()
    }

    public func installStatusItem() {}
    public func rebuildMenu() {}
}
