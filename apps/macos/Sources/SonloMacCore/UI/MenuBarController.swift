import AppKit
import Foundation
import Observation
import SwiftUI

@MainActor
public final class MenuBarController: NSObject, NSPopoverDelegate {
    private let model: AppModel
    private let onOpenSettings: @MainActor (SettingsSection?) -> Void
    private let onQuit: @MainActor () -> Void
    private var deviceRefreshTask: Task<Void, Never>?
    private var isHeadlessPopoverOpen = false

    public private(set) var statusItem: NSStatusItem?
    public private(set) var popover: NSPopover?

    public var isPopoverShown: Bool {
        (popover?.isShown ?? false) || isHeadlessPopoverOpen
    }

    public init(
        model: AppModel,
        onOpenSettingsSection: @escaping @MainActor (SettingsSection?) -> Void,
        onQuit: @escaping @MainActor () -> Void = { NSApp.terminate(nil) }
    ) {
        self.model = model
        self.onOpenSettings = onOpenSettingsSection
        self.onQuit = onQuit
        super.init()
        startObserving()
    }

    public convenience init(
        model: AppModel,
        onOpenSettings: @escaping @MainActor () -> Void,
        onQuit: @escaping @MainActor () -> Void = { NSApp.terminate(nil) }
    ) {
        self.init(
            model: model,
            onOpenSettingsSection: { section in
                if let section {
                    model.selectedSection = section
                }
                onOpenSettings()
            },
            onQuit: onQuit
        )
    }

    private func startObserving() {
        withObservationTracking {
            _ = model.transportState
            _ = model.statusLabel
            _ = model.isSessionRunning
            _ = model.isPTTPressed
        } onChange: { [weak self] in
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.updateStatusIcon()
                self.startObserving()
            }
        }
    }

    public func installStatusItem() {
        guard statusItem == nil else { return }
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        if let button = item.button {
            button.target = self
            button.action = #selector(handleStatusItemClick(_:))
            button.sendAction(on: [.leftMouseUp])
        }
        self.statusItem = item
        updateStatusIcon()
    }

    public func togglePopover() {
        if isPopoverShown {
            closePopover()
        } else {
            openPopover()
        }
    }

    public func openPopover() {
        let targetPopover = ensurePopover()
        model.refreshPermissionStatus()
        scheduleDeviceRefresh()

        if let button = statusItem?.button, button.window != nil {
            isHeadlessPopoverOpen = false
            targetPopover.show(relativeTo: button.bounds, of: button, preferredEdge: .minY)
            targetPopover.contentViewController?.view.window?.makeKey()
        } else {
            isHeadlessPopoverOpen = true
        }
    }

    public func closePopover() {
        isHeadlessPopoverOpen = false
        popover?.performClose(nil)
    }

    public func handlePrimaryStartOrStopAction() {
        if model.isSessionRunning {
            model.stopSession()
            return
        }

        if let missingSection = model.requestStartOrRouteToSetup() {
            closePopover()
            onOpenSettings(missingSection)
        }
    }

    public func handleOpenSettings(section: SettingsSection? = nil) {
        closePopover()
        onOpenSettings(section)
    }

    public func handleQuit() {
        closePopover()
        model.handleSystemSafetyEvent(.appWillTerminate)
        onQuit()
    }

    private func ensurePopover() -> NSPopover {
        if let existing = popover {
            return existing
        }

        let created = NSPopover()
        created.behavior = .transient
        created.animates = true
        created.delegate = self

        let rootView = MenuBarPopoverView(
            model: model,
            onPrimaryAction: { [weak self] in
                self?.handlePrimaryStartOrStopAction()
            },
            onOpenSettings: { [weak self] section in
                self?.handleOpenSettings(section: section)
            },
            onQuit: { [weak self] in
                self?.handleQuit()
            }
        )
        let hostingController = NSHostingController(rootView: rootView)
        hostingController.sizingOptions = [.preferredContentSize]
        created.contentViewController = hostingController

        self.popover = created
        return created
    }

    private func scheduleDeviceRefresh() {
        guard deviceRefreshTask == nil else { return }
        deviceRefreshTask = Task { @MainActor [weak self] in
            defer { self?.deviceRefreshTask = nil }
            await self?.model.refreshDevices()
        }
    }

    private func updateStatusIcon() {
        guard let button = statusItem?.button else { return }
        let symbolName: String
        if model.transportState.isLiveSpeaking || model.isPTTPressed {
            symbolName = "waveform.badge.mic"
        } else if model.isSessionRunning {
            symbolName = "waveform.circle.fill"
        } else {
            symbolName = "waveform"
        }

        let image = NSImage(systemSymbolName: symbolName, accessibilityDescription: "Sonlo 实时语音翻译")
            ?? NSImage(systemSymbolName: "waveform", accessibilityDescription: "Sonlo")
        image?.isTemplate = true
        button.image = image
        button.toolTip = "Sonlo · \(model.statusLabel)"
    }

    @objc private func handleStatusItemClick(_ sender: Any?) {
        togglePopover()
    }

    public func popoverDidClose(_ notification: Notification) {
        isHeadlessPopoverOpen = false
    }
}
