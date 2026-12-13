import AppKit
import Foundation

@MainActor
public final class AppCoordinator: NSObject, NSApplicationDelegate {
    public let model: AppModel
    public let settingsWindowController: SettingsWindowController
    public let menuBarController: MenuBarController
    public let hudController: FloatingHUDController

    private let lifecycleMonitor: any SystemLifecycleMonitoring
    private let installStatusItemOnLaunch: Bool

    public init(
        model: AppModel,
        lifecycleMonitor: any SystemLifecycleMonitoring = SystemLifecycleMonitor(),
        activateApplication: @escaping @MainActor () -> Void = {
            NSApp.activate(ignoringOtherApps: true)
        },
        installStatusItemOnLaunch: Bool = true
    ) {
        self.model = model
        self.lifecycleMonitor = lifecycleMonitor
        self.installStatusItemOnLaunch = installStatusItemOnLaunch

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
        super.init()
    }

    @discardableResult
    public func openSettings(section: SettingsSection? = nil) -> NSWindow {
        settingsWindowController.openSettings(section: section)
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        // Quiet launch: keep menu-bar-only accessory mode, never open settings or prompt mic/capture.
        if installStatusItemOnLaunch {
            menuBarController.installStatusItem()
        }
        lifecycleMonitor.start { [weak self] event in
            self?.model.handleSystemSafetyEvent(event)
        }
    }

    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        _ = openSettings()
        return true
    }

    public func applicationWillTerminate(_ notification: Notification) {
        model.handleSystemSafetyEvent(.appWillTerminate)
        lifecycleMonitor.stop()
        hudController.hide()
    }
}
