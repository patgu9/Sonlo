import AppKit
import Foundation
import SwiftUI

@MainActor
public final class SettingsWindowController: NSObject, NSWindowDelegate {
    private let model: AppModel
    private let uiState = SettingsTransientState()
    private let activateApplication: @MainActor () -> Void

    public private(set) var window: NSWindow?

    public init(
        model: AppModel,
        activateApplication: @escaping @MainActor () -> Void = {
            NSApp.activate(ignoringOtherApps: true)
        }
    ) {
        self.model = model
        self.activateApplication = activateApplication
        super.init()
    }

    @discardableResult
    public func openSettings(section: SettingsSection? = nil) -> NSWindow {
        if let section {
            model.selectedSection = section
        }
        model.refreshPermissionStatus()

        let targetWindow = ensureWindow()
        activateApplication()
        targetWindow.makeKeyAndOrderFront(nil)
        targetWindow.orderFrontRegardless()
        return targetWindow
    }

    private func ensureWindow() -> NSWindow {
        if let existing = window {
            return existing
        }

        let hostingView = NSHostingView(rootView: SettingsRootView(model: model, uiState: uiState))
        let created = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 820, height: 580),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        created.title = "Sonlo 设置"
        created.titleVisibility = .hidden
        created.titlebarAppearsTransparent = true
        created.toolbarStyle = .unified
        created.isMovableByWindowBackground = true
        created.isReleasedWhenClosed = false
        created.minSize = NSSize(width: 720, height: 500)
        created.contentView = hostingView
        created.delegate = self
        created.center()

        self.window = created
        return created
    }

    public func windowShouldClose(_ sender: NSWindow) -> Bool {
        // Keep the single NSWindow instance alive for clean reuse on next openSettings().
        uiState.clearSensitiveDraft()
        sender.orderOut(nil)
        return false
    }
}
