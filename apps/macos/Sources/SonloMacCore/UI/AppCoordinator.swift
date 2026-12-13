import AppKit
import Foundation

@MainActor
public final class AppCoordinator: NSObject, NSApplicationDelegate {
    public let model: AppModel
    public let settingsWindowController: SettingsWindowController
    public let menuBarController: MenuBarController
    public let hudController: FloatingHUDController

    public init(
        model: AppModel,
        lifecycleMonitor: any SystemLifecycleMonitoring = SystemLifecycleMonitor(),
        activateApplication: @escaping @MainActor () -> Void = {
            NSApp.activate(ignoringOtherApps: true)
        },
        installStatusItemOnLaunch: Bool = true
    ) {
        self.model = model
        let settingsController = SettingsWindowController(
            model: model,
            activateApplication: activateApplication
        )
        self.settingsWindowController = settingsController
        self.hudController = FloatingHUDController(model: model)
        self.menuBarController = MenuBarController(
            model: model,
            onOpenSettings: { _ = settingsController.openSettings() }
        )
        _ = (lifecycleMonitor, installStatusItemOnLaunch)
        super.init()
    }

    @discardableResult
    public func openSettings(section: SettingsSection? = nil) -> NSWindow {
        settingsWindowController.openSettings(section: section)
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {}

    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        false
    }

    public func applicationWillTerminate(_ notification: Notification) {}
}
