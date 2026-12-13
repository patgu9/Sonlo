import AppKit
import Foundation
import Observation
import SwiftUI

@MainActor
public final class SettingsWindowController: NSObject, NSWindowDelegate, NSToolbarDelegate {
    private static let toolbarIdentifier = NSToolbar.Identifier("dev.sonlo.settings.toolbar")

    private let model: AppModel
    public let uiState = SettingsTransientState()
    private let activateApplication: @MainActor () -> Void
    private var deviceRefreshTask: Task<Void, Never>?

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
        startObservingSelection()
    }

    private func startObservingSelection() {
        withObservationTracking {
            _ = model.selectedSection
        } onChange: { [weak self] in
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.syncWindowChrome()
                self.startObservingSelection()
            }
        }
    }

    @discardableResult
    public func openSettings(section: SettingsSection? = nil) -> NSWindow {
        if let section {
            model.selectedSection = section
        }
        model.refreshPermissionStatus()

        let targetWindow = ensureWindow()
        syncWindowChrome()
        scheduleDeviceRefresh()
        if targetWindow.isMiniaturized {
            targetWindow.deminiaturize(nil)
        }
        activateApplication()
        targetWindow.makeKeyAndOrderFront(nil)
        targetWindow.orderFrontRegardless()
        return targetWindow
    }

    @discardableResult
    public func openAPIKeyWindow() -> NSWindow { NSWindow() }

    func saveAPIKeyDraft() {}

    private func ensureWindow() -> NSWindow {
        if let existing = window {
            return existing
        }

        let hostingView = NSHostingView(rootView: SettingsRootView(model: model, uiState: uiState))
        let created = NSWindow(
            contentRect: NSRect(
                x: 0,
                y: 0,
                width: SonloDesignTokens.settingsDefaultWidth,
                height: SonloDesignTokens.settingsDefaultHeight
            ),
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered,
            defer: false
        )

        let toolbar = NSToolbar(identifier: Self.toolbarIdentifier)
        toolbar.delegate = self
        toolbar.displayMode = .iconAndLabel
        toolbar.allowsUserCustomization = false
        toolbar.autosavesConfiguration = false
        toolbar.selectedItemIdentifier = model.selectedSection.toolbarItemIdentifier

        created.toolbar = toolbar
        created.toolbarStyle = .preference
        created.titleVisibility = .visible
        created.title = model.selectedSection.title
        created.isReleasedWhenClosed = false
        created.minSize = NSSize(
            width: SonloDesignTokens.settingsMinWidth,
            height: SonloDesignTokens.settingsMinHeight
        )
        created.contentView = hostingView
        created.delegate = self
        created.center()

        self.window = created
        return created
    }

    private func syncWindowChrome() {
        guard let window else { return }
        let section = model.selectedSection
        window.title = section.title
        if window.toolbar?.selectedItemIdentifier != section.toolbarItemIdentifier {
            window.toolbar?.selectedItemIdentifier = section.toolbarItemIdentifier
        }
    }

    private func scheduleDeviceRefresh() {
        guard deviceRefreshTask == nil else { return }
        deviceRefreshTask = Task { @MainActor [weak self] in
            defer { self?.deviceRefreshTask = nil }
            await self?.model.refreshDevices()
        }
    }

    @objc private func handleToolbarItemSelection(_ sender: NSToolbarItem) {
        guard let section = SettingsSection.allCases.first(where: {
            $0.toolbarItemIdentifier == sender.itemIdentifier
        }) else {
            return
        }
        model.selectedSection = section
        syncWindowChrome()
    }

    public func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        SettingsSection.allCases.map(\.toolbarItemIdentifier)
    }

    public func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        SettingsSection.allCases.map(\.toolbarItemIdentifier)
    }

    public func toolbarSelectableItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        SettingsSection.allCases.map(\.toolbarItemIdentifier)
    }

    public func toolbar(
        _ toolbar: NSToolbar,
        itemForItemIdentifier itemIdentifier: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        guard let section = SettingsSection.allCases.first(where: {
            $0.toolbarItemIdentifier == itemIdentifier
        }) else {
            return nil
        }

        let item = NSToolbarItem(itemIdentifier: itemIdentifier)
        item.label = section.title
        item.paletteLabel = section.title
        item.image = NSImage(
            systemSymbolName: section.symbolName,
            accessibilityDescription: section.title
        )
        item.target = self
        item.action = #selector(handleToolbarItemSelection(_:))
        return item
    }

    public func windowDidDeminiaturize(_ notification: Notification) {
        model.refreshPermissionStatus()
        scheduleDeviceRefresh()
    }

    public func windowShouldClose(_ sender: NSWindow) -> Bool {
        uiState.clearSensitiveDraft()
        sender.orderOut(nil)
        return false
    }

    public func windowWillClose(_ notification: Notification) {
        uiState.clearSensitiveDraft()
    }
}
