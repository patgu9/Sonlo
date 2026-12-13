import AppKit
import Foundation
import Observation

@MainActor
public final class MenuBarController: NSObject, NSMenuDelegate {
    private let model: AppModel
    private let onOpenSettings: @MainActor (SettingsSection?) -> Void
    private let onCheckForUpdates: @MainActor () -> Void
    private let onQuit: @MainActor () -> Void
    private let activateApplication: @MainActor () -> Void

    public private(set) var statusItem: NSStatusItem?
    public let menu: NSMenu = NSMenu()
    public private(set) var isMenuOpen: Bool = false

    public init(
        model: AppModel,
        onOpenSettingsSection: @escaping @MainActor (SettingsSection?) -> Void,
        onCheckForUpdates: (@MainActor () -> Void)? = nil,
        onQuit: @escaping @MainActor () -> Void = { NSApp.terminate(nil) },
        activateApplication: @escaping @MainActor () -> Void = {
            NSApp.activate(ignoringOtherApps: true)
        }
    ) {
        self.model = model
        self.onOpenSettings = onOpenSettingsSection
        self.onCheckForUpdates = onCheckForUpdates ?? {}
        self.onQuit = onQuit
        self.activateApplication = activateApplication
        super.init()
        menu.autoenablesItems = false
        menu.delegate = self
    }

    public convenience init(
        model: AppModel,
        onOpenSettings: @escaping @MainActor () -> Void,
        onCheckForUpdates: (@MainActor () -> Void)? = nil,
        onQuit: @escaping @MainActor () -> Void = { NSApp.terminate(nil) },
        activateApplication: @escaping @MainActor () -> Void = {
            NSApp.activate(ignoringOtherApps: true)
        }
    ) {
        self.init(
            model: model,
            onOpenSettingsSection: { section in
                if let section {
                    model.selectedSection = section
                }
                onOpenSettings()
            },
            onCheckForUpdates: onCheckForUpdates,
            onQuit: onQuit,
            activateApplication: activateApplication
        )
    }

    public func installStatusItem() {}

    public func dismissMenu() {}

    public func handlePrimaryStartOrStopAction() {}

    public func handleOpenSettings(section: SettingsSection? = nil) {
        _ = section
    }

    public func handleCheckForUpdates() {}

    public func handleQuit() {}

    public func menuWillOpen(_ menu: NSMenu) {
        _ = menu
    }

    public func menuDidClose(_ menu: NSMenu) {
        _ = menu
    }
}
