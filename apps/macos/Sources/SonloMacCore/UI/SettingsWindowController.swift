import AppKit
import Combine
import Foundation
import Observation
import SwiftUI

@MainActor
public final class SettingsWindowController: NSObject, NSWindowDelegate {
    private var keyEditor: NSWindow?

    private let model: AppModel
    private let sidebarFocusRequest = PassthroughSubject<SettingsSection?, Never>()
    private var requestedModel: TranslationModel = .livePrompt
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
        model.recheckAndRebindHotkey()

        let targetWindow = ensureWindow()
        syncWindowChrome()
        scheduleDeviceRefresh()
        if targetWindow.isMiniaturized {
            targetWindow.deminiaturize(nil)
        }
        activateApplication()
        targetWindow.makeKeyAndOrderFront(nil)
        targetWindow.orderFrontRegardless()
        DispatchQueue.main.async { [weak self] in
            guard let self, self.window?.isVisible == true else { return }
            self.sidebarFocusRequest.send(self.model.selectedSection)
        }
        model.voicePage.setWindowVisible(true, model: model)
        return targetWindow
    }

    @discardableResult
    public func openAPIKeyWindow(for requestedModel: TranslationModel = .livePrompt) -> NSWindow {
        self.requestedModel = requestedModel
        let editor: NSWindow
        if let keyEditor {
            editor = keyEditor
        } else {
            editor = APIKeyWindow(
                contentRect: NSRect(x: 0, y: 0, width: 420, height: 190),
                styleMask: [.titled, .closable],
                backing: .buffered,
                defer: false
            )
            editor.title = "Google · API 密钥"
            editor.isReleasedWhenClosed = false
            editor.delegate = self
            editor.contentView = NSHostingView(rootView: APIKeyEditorView(
                uiState: uiState,
                save: { [weak self] in self?.saveAPIKeyDraft() },
                cancel: { [weak editor] in editor?.close() }
            ))
            editor.center()
            keyEditor = editor
        }
        activateApplication()
        editor.makeKeyAndOrderFront(nil)
        return editor
    }

    func saveAPIKeyDraft() {
        guard let keyEditor, uiState.canSaveDraft else { return }
        if model.saveAPIKey(uiState.draftAPIKey, enabling: requestedModel) {
            keyEditor.close()
        } else {
            uiState.saveError = model.lastErrorMessage
        }
    }

    private func ensureWindow() -> NSWindow {
        if let existing = window {
            return existing
        }

        let hostingView = NSHostingView(rootView: SettingsRootView(
            model: model, sidebarFocusRequest: sidebarFocusRequest
        ) { [weak self] option in
            self?.openAPIKeyWindow(for: option)
        })
        hostingView.safeAreaRegions = []
        hostingView.sizingOptions = [.minSize]
        let created = NSWindow(
            contentRect: NSRect(
                x: 0,
                y: 0,
                width: SonloDesignTokens.settingsDefaultWidth,
                height: SonloDesignTokens.settingsDefaultHeight
            ),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )

        created.titlebarAppearsTransparent = true
        created.titleVisibility = .hidden
        created.titlebarSeparatorStyle = .none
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
        window?.title = model.selectedSection.title
    }

    private func scheduleDeviceRefresh() {
        guard deviceRefreshTask == nil else { return }
        deviceRefreshTask = Task { @MainActor [weak self] in
            defer { self?.deviceRefreshTask = nil }
            await self?.model.refreshDevices()
        }
    }

    public func windowDidMiniaturize(_ notification: Notification) {
        guard let target = notification.object as? NSWindow, target === window else { return }
        model.voicePage.setWindowVisible(false, model: model)
    }

    public func windowDidDeminiaturize(_ notification: Notification) {
        guard let target = notification.object as? NSWindow, target === window else { return }
        model.voicePage.setWindowVisible(true, model: model)
        model.refreshPermissionStatus()
        model.recheckAndRebindHotkey()
        scheduleDeviceRefresh()
    }

    public func windowWillClose(_ notification: Notification) {
        if let closing = notification.object as? NSWindow, closing === keyEditor {
            keyEditor = nil
        } else {
            sidebarFocusRequest.send(nil)
            model.voicePage.setWindowVisible(false, model: model)
            model.cancelHotkeyRecording()
            keyEditor?.close()
        }
        uiState.clearSensitiveDraft()
    }
}

private final class APIKeyWindow: NSWindow {
    override func cancelOperation(_ sender: Any?) {
        close()
    }
}

extension SettingsWindowController {
    public func windowDidBecomeKey(_ notification: Notification) {
        guard let target = notification.object as? NSWindow, target === window else { return }
        model.recheckAndRebindHotkey()
    }

    public func windowDidResignKey(_ notification: Notification) {
        guard let target = notification.object as? NSWindow, target === window else { return }
        model.cancelHotkeyRecording()
    }
}
