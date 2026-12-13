import AppKit
import Foundation
import Testing
@testable import SonloMacCore

@Suite("UI Lifecycle & Window Reuse", .serialized)
struct UILifecycleTests {
    @MainActor
    private func makeIsolatedModel(
        apiKey: String? = "test-key",
        micState: MicrophoneAuthorizationState = .authorized,
        hotkeySucceeds: Bool = true
    ) -> (AppModel, EphemeralUserDefaults, FakeEngineClient, FakeMicrophonePermissionProvider, FakeHotkeyController) {
        let ephemeral = EphemeralUserDefaults()
        let engine = FakeEngineClient()
        let mic = FakeMicrophonePermissionProvider(state: micState)
        let hotkey = FakeHotkeyController()
        hotkey.shouldSucceed = hotkeySucceeds
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: apiKey),
            microphonePermissionProvider: mic,
            hotkeyController: hotkey,
            engineClient: engine
        )
        return (model, ephemeral, engine, mic, hotkey)
    }

    @MainActor
    private func waitForCondition(
        maxYields: Int = 50,
        _ predicate: @MainActor () -> Bool
    ) async {
        for _ in 0..<maxYields {
            if predicate() {
                return
            }
            await Task.yield()
        }
    }

    private func findMenuItem(
        in menu: NSMenu,
        keyEquivalent: String,
        modifiers: NSEvent.ModifierFlags
    ) -> NSMenuItem? {
        for item in menu.items {
            if item.keyEquivalent == keyEquivalent && item.keyEquivalentModifierMask == modifiers {
                return item
            }
            if let submenu = item.submenu,
               let match = findMenuItem(in: submenu, keyEquivalent: keyEquivalent, modifiers: modifiers)
            {
                return match
            }
        }
        return nil
    }

    private func makeKeyEvent(
        characters: String,
        charactersIgnoringModifiers: String? = nil,
        modifiers: NSEvent.ModifierFlags,
        keyCode: UInt16 = 0
    ) throws -> NSEvent {
        try #require(
            NSEvent.keyEvent(
                with: .keyDown,
                location: .zero,
                modifierFlags: modifiers,
                timestamp: 0,
                windowNumber: 0,
                context: nil,
                characters: characters,
                charactersIgnoringModifiers: charactersIgnoringModifiers ?? characters,
                isARepeat: false,
                keyCode: keyCode
            )
        )
    }

    @MainActor
    @Test func settingsWindowControllerReusesSingleForegroundWindowAcrossOpenAndClose() throws {
        let (model, ephemeral, _, _, _) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        var activationCount = 0
        let controller = SettingsWindowController(
            model: model,
            activateApplication: { activationCount += 1 }
        )

        let firstWindow = controller.openSettings(section: .apiKey)
        #expect(model.selectedSection == .apiKey)
        #expect(activationCount == 1)
        #expect(controller.window === firstWindow)
        #expect(firstWindow.toolbarStyle == .preference)
        #expect(firstWindow.minSize.width >= 500)
        #expect(firstWindow.minSize.height >= 440)

        let toolbar = try #require(firstWindow.toolbar)
        #expect(toolbar.items.count == 3)
        #expect(toolbar.items.map(\.label) == ["通用", "音频", "API 密钥"])
        #expect(toolbar.selectedItemIdentifier == SettingsSection.apiKey.toolbarItemIdentifier)
        #expect(firstWindow.title == "API 密钥")

        let secondWindow = controller.openSettings(section: .audio)
        #expect(secondWindow === firstWindow)
        #expect(model.selectedSection == .audio)
        #expect(toolbar.selectedItemIdentifier == SettingsSection.audio.toolbarItemIdentifier)
        #expect(firstWindow.title == "音频")
        #expect(activationCount == 2)

        controller.uiState.draftAPIKey = "AIza-secret-draft-never-retained"
        #expect(!String(reflecting: controller.uiState).contains("AIza-secret-draft-never-retained"))

        try #require(firstWindow.isReleasedWhenClosed == false)
        firstWindow.performClose(nil)
        #expect(controller.uiState.draftAPIKey.isEmpty)

        let reopenedWindow = controller.openSettings(section: .general)
        #expect(reopenedWindow === firstWindow)
        #expect(model.selectedSection == .general)
        #expect(toolbar.selectedItemIdentifier == SettingsSection.general.toolbarItemIdentifier)
        #expect(firstWindow.title == "通用")
        #expect(activationCount == 3)
        reopenedWindow.close()
    }

    @MainActor
    @Test func appCoordinatorLaunchesQuietlyAndReopenOpensReusableSettingsWindow() {
        let (model, ephemeral, engine, mic, _) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        let lifecycle = FakeLifecycleMonitor()
        var activationCount = 0
        let coordinator = AppCoordinator(
            model: model,
            lifecycleMonitor: lifecycle,
            activateApplication: { activationCount += 1 },
            installStatusItemOnLaunch: false
        )

        coordinator.applicationDidFinishLaunching(Notification(name: NSApplication.didFinishLaunchingNotification))

        #expect(coordinator.settingsWindowController.window == nil)
        #expect(lifecycle.started == true)
        #expect(mic.requestCallCount == 0)
        #expect(engine.snapshotState().sessions.isEmpty)

        let handled1 = coordinator.applicationShouldHandleReopen(NSApplication.shared, hasVisibleWindows: false)
        #expect(handled1 == true)
        let win1 = coordinator.settingsWindowController.window
        #expect(win1 != nil)
        #expect(activationCount == 1)

        let handled2 = coordinator.applicationShouldHandleReopen(NSApplication.shared, hasVisibleWindows: true)
        #expect(handled2 == true)
        #expect(coordinator.settingsWindowController.window === win1)
        #expect(activationCount == 2)
        win1?.close()
    }

    @MainActor
    @Test func menuBarPopoverOpensRefreshesStateAndHandlesFooterActions() async throws {
        let (model, ephemeral, engine, mic, hotkey) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        var openedSections: [SettingsSection?] = []
        var quitCalled = 0
        let menuController = MenuBarController(
            model: model,
            onOpenSettingsSection: { section in openedSections.append(section) },
            onQuit: { quitCalled += 1 }
        )

        #expect(menuController.isPopoverShown == false)
        menuController.togglePopover()
        #expect(menuController.isPopoverShown == true)
        let popover = try #require(menuController.popover)
        #expect(popover.behavior == .transient)
        #expect(mic.requestCallCount == 0)

        await waitForCondition { engine.snapshotState().queryCount >= 1 && model.deviceSnapshot != nil }
        #expect(engine.snapshotState().queryCount == 1)

        menuController.togglePopover()
        #expect(menuController.isPopoverShown == false)

        menuController.openPopover()
        #expect(menuController.isPopoverShown == true)
        menuController.handleOpenSettings(section: .audio)
        #expect(menuController.isPopoverShown == false)
        #expect(openedSections == [.audio])
        #expect(quitCalled == 0)

        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        hotkey.simulatePress()
        #expect(model.isPTTPressed == true)

        menuController.openPopover()
        #expect(menuController.isPopoverShown == true)
        menuController.handleQuit()
        #expect(menuController.isPopoverShown == false)
        #expect(session.commands().contains(.lock))
        #expect(model.isSessionRunning == false)
        #expect(model.isPTTPressed == false)
        #expect(hotkey.unregisterCount >= 1)
        #expect(quitCalled == 1)
    }

    @MainActor
    @Test func floatingHUDUsesSingleNonActivatingPanelAndAdaptsSizeAcrossModes() async throws {
        let (model, ephemeral, engine, _, hotkey) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        let hud = FloatingHUDController(model: model)
        hud.syncVisibility()
        #expect(hud.panel == nil)

        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        hud.syncVisibility()
        let firstPanel = try #require(hud.panel)
        #expect(firstPanel.canBecomeKey == false)
        #expect(firstPanel.canBecomeMain == false)
        #expect(firstPanel.styleMask.contains(.nonactivatingPanel) == true)
        #expect(firstPanel.isVisible == true)
        #expect(model.hudPresentationMode == .compactPill)
        let compactHeight = firstPanel.frame.height
        #expect(compactHeight > 0 && compactHeight <= 44)
        #expect(firstPanel.frame.width <= 420)

        hud.syncVisibility()
        #expect(hud.panel === firstPanel)

        model.setHideHUDWhenIdle(true)
        hud.syncVisibility()
        #expect(firstPanel.isVisible == false)

        session.emit(.message(.event(.connectionStatus(degraded: true, message: "connection_degraded"))))
        await Task.yield()
        hud.syncVisibility()
        #expect(firstPanel.isVisible == true)

        hotkey.simulatePress()
        session.emit(.message(.event(.stateChanged(state: .translating, stateLabel: "拾音与翻译中", targetLang: "en"))))
        session.emit(.message(.event(.transcriptUpdate(
            turnGen: 1,
            isInput: true,
            text: "这是一段比较长的中文实时语音转写内容，用于验证悬浮字幕窗口在多行换行时能够自动增高而不会裁切。",
            languageCode: "zh-CN",
            finished: false
        ))))
        session.emit(.message(.event(.transcriptUpdate(
            turnGen: 1,
            isInput: false,
            text: "This is a longer real-time bilingual translation output spanning multiple lines to confirm that the floating HUD expands dynamically without clipping any visible caption lines.",
            languageCode: "en",
            finished: false
        ))))
        await Task.yield()

        hud.syncVisibility()
        #expect(model.hudPresentationMode == .liveCaption)
        #expect(hud.panel === firstPanel)
        #expect(firstPanel.isVisible == true)
        #expect(firstPanel.frame.width <= 420)
        #expect(firstPanel.frame.height > compactHeight)

        model.stopSession()
        hud.syncVisibility()
        #expect(hud.panel?.isVisible == false)
    }

    @MainActor
    @Test func mainMenuProvidesStandardEditWindowAndAppShortcuts() throws {
        let previousMainMenu = NSApplication.shared.mainMenu
        NSApplication.shared.mainMenu = nil
        defer { NSApplication.shared.mainMenu = previousMainMenu }

        let (model, ephemeral, _, _, _) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        let lifecycle = FakeLifecycleMonitor()
        var activationCount = 0
        let coordinator = AppCoordinator(
            model: model,
            lifecycleMonitor: lifecycle,
            activateApplication: { activationCount += 1 },
            installStatusItemOnLaunch: false
        )

        coordinator.applicationDidFinishLaunching(
            Notification(name: NSApplication.didFinishLaunchingNotification)
        )

        let mainMenu = try #require(NSApplication.shared.mainMenu)

        // Standard Edit shortcuts must route via First Responder (target == nil) for SecureField & TextField.
        let pasteItem = try #require(findMenuItem(in: mainMenu, keyEquivalent: "v", modifiers: [.command]))
        #expect(pasteItem.action == #selector(NSText.paste(_:)))
        #expect(pasteItem.target == nil)

        let copyItem = try #require(findMenuItem(in: mainMenu, keyEquivalent: "c", modifiers: [.command]))
        #expect(copyItem.action == #selector(NSText.copy(_:)))
        #expect(copyItem.target == nil)

        let cutItem = try #require(findMenuItem(in: mainMenu, keyEquivalent: "x", modifiers: [.command]))
        #expect(cutItem.action == #selector(NSText.cut(_:)))
        #expect(cutItem.target == nil)

        let selectAllItem = try #require(findMenuItem(in: mainMenu, keyEquivalent: "a", modifiers: [.command]))
        #expect(selectAllItem.action == #selector(NSText.selectAll(_:)))
        #expect(selectAllItem.target == nil)

        let undoItem = try #require(findMenuItem(in: mainMenu, keyEquivalent: "z", modifiers: [.command]))
        #expect(undoItem.action == Selector(("undo:")))
        #expect(undoItem.target == nil)

        let redoItem = try #require(
            findMenuItem(in: mainMenu, keyEquivalent: "Z", modifiers: [.command, .shift])
                ?? findMenuItem(in: mainMenu, keyEquivalent: "z", modifiers: [.command, .shift])
        )
        #expect(redoItem.action == Selector(("redo:")))
        #expect(redoItem.target == nil)

        // Verify real NSTextField (search) and NSSecureTextField (API key) field editors respond to Edit selectors
        // without touching the real system clipboard.
        let scratchWindow = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 320, height: 120),
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false
        )
        scratchWindow.isReleasedWhenClosed = false
        defer { scratchWindow.close() }

        let searchField = NSTextField(frame: NSRect(x: 10, y: 60, width: 280, height: 24))
        searchField.stringValue = "ja-JP"
        let secureField = NSSecureTextField(frame: NSRect(x: 10, y: 20, width: 280, height: 24))
        secureField.stringValue = "AIza-fake-draft"
        scratchWindow.contentView?.addSubview(searchField)
        scratchWindow.contentView?.addSubview(secureField)

        #expect(scratchWindow.makeFirstResponder(searchField))
        let searchEditor = try #require(searchField.currentEditor() as? NSTextView)
        #expect(searchEditor.responds(to: pasteItem.action!))
        #expect(searchEditor.responds(to: copyItem.action!))
        #expect(searchEditor.responds(to: cutItem.action!))
        #expect(searchEditor.responds(to: selectAllItem.action!))
        searchEditor.selectedRange = NSRange(location: 0, length: 0)
        _ = NSApplication.shared.sendAction(selectAllItem.action!, to: searchEditor, from: selectAllItem)
        #expect(searchEditor.selectedRange == NSRange(location: 0, length: 5))

        #expect(scratchWindow.makeFirstResponder(secureField))
        let secureEditor = try #require(secureField.currentEditor() as? NSTextView)
        #expect(secureEditor.responds(to: pasteItem.action!))
        #expect(secureEditor.responds(to: selectAllItem.action!))
        secureEditor.selectedRange = NSRange(location: 0, length: 0)
        _ = NSApplication.shared.sendAction(selectAllItem.action!, to: secureEditor, from: selectAllItem)
        #expect(secureEditor.selectedRange == NSRange(location: 0, length: 15))

        // Cmd+, must open Settings in foreground via mainMenu key equivalent dispatch.
        let settingsItem = try #require(findMenuItem(in: mainMenu, keyEquivalent: ",", modifiers: [.command]))
        #expect(settingsItem.action != nil)
        let cmdComma = try makeKeyEvent(characters: ",", modifiers: [.command])
        #expect(mainMenu.performKeyEquivalent(with: cmdComma) == true)
        let settingsWindow = try #require(coordinator.settingsWindowController.window)
        #expect(activationCount == 1)
        #expect(settingsWindow.isVisible == true)

        // Cmd+W must close/hide the settings window via performClose(_:) while preserving reuse.
        let closeItem = try #require(findMenuItem(in: mainMenu, keyEquivalent: "w", modifiers: [.command]))
        #expect(closeItem.action == #selector(NSWindow.performClose(_:)))
        #expect(closeItem.target == nil)
        _ = NSApplication.shared.sendAction(closeItem.action!, to: settingsWindow, from: closeItem)
        #expect(settingsWindow.isVisible == false)
        #expect(coordinator.settingsWindowController.window === settingsWindow)

        // Cmd+Q must exist in mainMenu.
        let quitItem = try #require(findMenuItem(in: mainMenu, keyEquivalent: "q", modifiers: [.command]))
        #expect(quitItem.action != nil)
    }

    @MainActor
    @Test func menuBarStartRoutesMissingPrerequisitesAndStartsWhenReady() throws {
        do {
            let (model, ephemeral, engine, mic, _) = makeIsolatedModel(apiKey: "test-key", micState: .notDetermined)
            defer { ephemeral.cleanup() }

            var activationCount = 0
            let coordinator = AppCoordinator(
                model: model,
                lifecycleMonitor: FakeLifecycleMonitor(),
                activateApplication: { activationCount += 1 },
                installStatusItemOnLaunch: false
            )
            defer { coordinator.settingsWindowController.window?.close() }

            coordinator.menuBarController.openPopover()
            #expect(coordinator.menuBarController.isPopoverShown == true)

            coordinator.menuBarController.handlePrimaryStartOrStopAction()

            #expect(coordinator.menuBarController.isPopoverShown == false)
            #expect(coordinator.settingsWindowController.window != nil)
            #expect(coordinator.settingsWindowController.window?.isVisible == true)
            #expect(activationCount == 1)
            #expect(model.selectedSection == .audio)
            #expect(mic.requestCallCount == 0)
            #expect(engine.snapshotState().sessions.isEmpty)
            #expect(model.isSessionRunning == false)
        }

        do {
            let (model, ephemeral, engine, mic, _) = makeIsolatedModel(apiKey: "test-key", micState: .denied)
            defer { ephemeral.cleanup() }

            var activationCount = 0
            let coordinator = AppCoordinator(
                model: model,
                lifecycleMonitor: FakeLifecycleMonitor(),
                activateApplication: { activationCount += 1 },
                installStatusItemOnLaunch: false
            )
            defer { coordinator.settingsWindowController.window?.close() }

            coordinator.menuBarController.openPopover()
            coordinator.menuBarController.handlePrimaryStartOrStopAction()

            #expect(coordinator.menuBarController.isPopoverShown == false)
            #expect(coordinator.settingsWindowController.window != nil)
            #expect(activationCount == 1)
            #expect(model.selectedSection == .audio)
            #expect(mic.requestCallCount == 0)
            #expect(engine.snapshotState().sessions.isEmpty)
            #expect(model.isSessionRunning == false)
        }

        do {
            let (model, ephemeral, engine, mic, _) = makeIsolatedModel(apiKey: nil, micState: .authorized)
            defer { ephemeral.cleanup() }

            var activationCount = 0
            let coordinator = AppCoordinator(
                model: model,
                lifecycleMonitor: FakeLifecycleMonitor(),
                activateApplication: { activationCount += 1 },
                installStatusItemOnLaunch: false
            )
            defer { coordinator.settingsWindowController.window?.close() }

            coordinator.menuBarController.openPopover()
            coordinator.menuBarController.handlePrimaryStartOrStopAction()

            #expect(coordinator.menuBarController.isPopoverShown == false)
            #expect(coordinator.settingsWindowController.window != nil)
            #expect(coordinator.settingsWindowController.window?.isVisible == true)
            #expect(activationCount == 1)
            #expect(model.selectedSection == .apiKey)
            #expect(mic.requestCallCount == 0)
            #expect(engine.snapshotState().sessions.isEmpty)
            #expect(model.isSessionRunning == false)
        }

        do {
            let (model, ephemeral, engine, mic, _) = makeIsolatedModel(
                apiKey: "test-key",
                micState: .authorized,
                hotkeySucceeds: false
            )
            defer { ephemeral.cleanup() }

            var activationCount = 0
            let coordinator = AppCoordinator(
                model: model,
                lifecycleMonitor: FakeLifecycleMonitor(),
                activateApplication: { activationCount += 1 },
                installStatusItemOnLaunch: false
            )
            defer { coordinator.settingsWindowController.window?.close() }

            coordinator.menuBarController.openPopover()
            coordinator.menuBarController.handlePrimaryStartOrStopAction()

            #expect(coordinator.menuBarController.isPopoverShown == false)
            #expect(coordinator.settingsWindowController.window != nil)
            #expect(coordinator.settingsWindowController.window?.isVisible == true)
            #expect(activationCount == 1)
            #expect(model.selectedSection == .general)
            #expect(mic.requestCallCount == 0)
            #expect(engine.snapshotState().sessions.isEmpty)
            #expect(model.isSessionRunning == false)
        }

        do {
            let (model, ephemeral, engine, mic, _) = makeIsolatedModel(apiKey: "test-key", micState: .authorized)
            defer { ephemeral.cleanup() }

            var activationCount = 0
            let coordinator = AppCoordinator(
                model: model,
                lifecycleMonitor: FakeLifecycleMonitor(),
                activateApplication: { activationCount += 1 },
                installStatusItemOnLaunch: false
            )

            coordinator.menuBarController.openPopover()
            coordinator.menuBarController.handlePrimaryStartOrStopAction()

            #expect(model.isSessionRunning == true)
            #expect(engine.snapshotState().sessions.count == 1)
            #expect(coordinator.settingsWindowController.window == nil)
            #expect(activationCount == 0)
            #expect(mic.requestCallCount == 0)

            coordinator.menuBarController.handlePrimaryStartOrStopAction()
            #expect(model.isSessionRunning == false)
            #expect(coordinator.settingsWindowController.window == nil)
        }
    }

    @MainActor
    @Test func settingsWindowQueriesDevicesWhenOpenedAndRestoredFromMinimized() async throws {
        let (model, ephemeral, engine, mic, _) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        let controller = SettingsWindowController(
            model: model,
            activateApplication: {}
        )

        #expect(engine.snapshotState().queryCount == 0)
        #expect(model.deviceSnapshot == nil)

        // Opening settings must query devices and populate deviceSnapshot.
        let window = controller.openSettings(section: .audio)
        defer { window.close() }

        await waitForCondition { engine.snapshotState().queryCount >= 1 && model.deviceSnapshot != nil }
        #expect(engine.snapshotState().queryCount == 1)
        #expect(model.virtualMicReady == true)
        #expect(model.physicalMics.count == 2)

        // Restoring from minimized (windowDidDeminiaturize) must re-query devices and refresh permissions.
        engine.devicesResult = .success(
            FfiDeviceSnapshot(
                platform: .macOs,
                physicalMics: [
                    FfiAudioDevice(uid: "mic-usb", name: "External USB Mic", isDefault: true),
                ],
                virtualMicReady: false,
                defaultMicLoopback: false,
                outputRoute: .builtInSpeaker,
                aecCapability: .macOsVoiceProcessingIo
            )
        )
        mic.state = .denied

        (controller as NSWindowDelegate).windowDidDeminiaturize?(
            Notification(name: NSWindow.didDeminiaturizeNotification, object: window)
        )

        await waitForCondition { engine.snapshotState().queryCount >= 2 && model.physicalMics.count == 1 }
        #expect(engine.snapshotState().queryCount == 2)
        #expect(model.virtualMicReady == false)
        #expect(model.physicalMics.map(\.name) == ["External USB Mic"])
        #expect(model.microphonePermission == .denied)

        // Closing and reopening settings must query devices again.
        window.close()
        engine.devicesResult = .success(
            FfiDeviceSnapshot(
                platform: .macOs,
                physicalMics: [
                    FfiAudioDevice(uid: "mic-1", name: "Mic A", isDefault: true),
                    FfiAudioDevice(uid: "mic-2", name: "Mic B", isDefault: false),
                    FfiAudioDevice(uid: "mic-3", name: "Mic C", isDefault: false),
                ],
                virtualMicReady: true,
                defaultMicLoopback: false,
                outputRoute: .headphones,
                aecCapability: .macOsVoiceProcessingIo
            )
        )
        _ = controller.openSettings(section: .general)
        await waitForCondition { engine.snapshotState().queryCount >= 3 && model.physicalMics.count == 3 }
        #expect(engine.snapshotState().queryCount == 3)
        #expect(model.virtualMicReady == true)
        #expect(model.physicalMics.count == 3)
    }

    @MainActor
    @Test func menuBarPopoverActivatesAppOnWindowAnchorAndDismissesOnCancelOperation() throws {
        let (model, ephemeral, _, _, _) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        var activationCount = 0
        let coordinator = AppCoordinator(
            model: model,
            lifecycleMonitor: FakeLifecycleMonitor(),
            activateApplication: { activationCount += 1 },
            installStatusItemOnLaunch: false
        )

        let anchorWindow = NSWindow(
            contentRect: NSRect(x: 200, y: 200, width: 120, height: 40),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        anchorWindow.isReleasedWhenClosed = false
        let anchorView = NSView(frame: NSRect(x: 40, y: 8, width: 40, height: 24))
        anchorWindow.contentView?.addSubview(anchorView)
        anchorWindow.orderBack(nil)
        defer {
            coordinator.menuBarController.closePopover()
            anchorWindow.close()
        }

        coordinator.menuBarController.openPopover(relativeTo: anchorView)

        let popover = try #require(coordinator.menuBarController.popover)
        #expect(activationCount == 1)
        #expect(popover.isShown == true)
        #expect(coordinator.menuBarController.isPopoverShown == true)

        popover.animates = false
        let contentViewController = try #require(popover.contentViewController)
        #expect(contentViewController.responds(to: #selector(NSResponder.cancelOperation(_:))))
        contentViewController.cancelOperation(nil)

        #expect(popover.isShown == false)
        #expect(coordinator.menuBarController.isPopoverShown == false)
    }

    @MainActor
    @Test func readinessChecklistItemsRouteToMatchingSettingsTabsAndClosePopover() throws {
        let (model, ephemeral, engine, mic, _) = makeIsolatedModel(
            apiKey: nil,
            micState: .notDetermined,
            hotkeySucceeds: false
        )
        defer { ephemeral.cleanup() }

        var activationCount = 0
        let coordinator = AppCoordinator(
            model: model,
            lifecycleMonitor: FakeLifecycleMonitor(),
            activateApplication: { activationCount += 1 },
            installStatusItemOnLaunch: false
        )
        defer { coordinator.settingsWindowController.window?.close() }

        let expectedRouting: [(SetupPrerequisite, SettingsSection)] = [
            (.microphonePermission, .audio),
            (.apiKey, .apiKey),
            (.hotkey, .general),
        ]
        #expect(model.missingPrerequisites == expectedRouting.map(\.0))

        for (index, pair) in expectedRouting.enumerated() {
            let (item, expectedSection) = pair
            #expect(item.targetSection == expectedSection)

            coordinator.menuBarController.openPopover()
            #expect(coordinator.menuBarController.isPopoverShown == true)

            coordinator.menuBarController.handleOpenSettings(section: item.targetSection)

            #expect(coordinator.menuBarController.isPopoverShown == false)
            let settingsWindow = try #require(coordinator.settingsWindowController.window)
            #expect(settingsWindow.isVisible == true)
            #expect(model.selectedSection == expectedSection)
            #expect(settingsWindow.toolbar?.selectedItemIdentifier == expectedSection.toolbarItemIdentifier)
            #expect(activationCount == index + 1)
        }

        #expect(mic.requestCallCount == 0)
        #expect(engine.snapshotState().sessions.isEmpty)
        #expect(model.isSessionRunning == false)
    }

    @MainActor
    @Test func floatingHUDResizesDynamicallyWithoutClippingAcrossCompactShortAndLongCaptions() async throws {
        let (model, ephemeral, engine, _, hotkey) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        let hud = FloatingHUDController(model: model)
        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        hud.syncVisibility()
        let panel = try #require(hud.panel)
        let contentView = try #require(panel.contentView)
        let compactHeight = panel.frame.height
        #expect(model.hudPresentationMode == .compactPill)
        #expect(compactHeight > 0 && compactHeight <= 44)
        #expect(panel.frame.width <= SonloDesignTokens.hudMaxWidth)
        #expect(panel.frame.height == max(ceil(contentView.fittingSize.height), 28))

        hotkey.simulatePress()
        session.emit(.message(.event(.stateChanged(state: .translating, stateLabel: "拾音与翻译中", targetLang: "en"))))
        session.emit(.message(.event(.transcriptUpdate(
            turnGen: 1,
            isInput: true,
            text: "你好",
            languageCode: "zh-CN",
            finished: false
        ))))
        session.emit(.message(.event(.transcriptUpdate(
            turnGen: 1,
            isInput: false,
            text: "Hello",
            languageCode: "en",
            finished: false
        ))))
        await Task.yield()

        hud.syncVisibility()
        let shortCaptionHeight = panel.frame.height
        #expect(model.hudPresentationMode == .liveCaption)
        #expect(hud.panel === panel)
        #expect(panel.frame.width <= SonloDesignTokens.hudMaxWidth)
        #expect(shortCaptionHeight > compactHeight)
        #expect(panel.frame.height == max(ceil(contentView.fittingSize.height), 28))

        session.emit(.message(.event(.connectionStatus(degraded: true, message: "connection_degraded"))))
        session.emit(.message(.event(.transcriptUpdate(
            turnGen: 1,
            isInput: true,
            text: "这是一段包含两行内容的长中文实时语音转写文本，用于验证悬浮字幕在多行输入换行时能够完整显示并自动增高而不裁切。",
            languageCode: "zh-CN",
            finished: false
        ))))
        session.emit(.message(.event(.transcriptUpdate(
            turnGen: 1,
            isInput: false,
            text: "This is a much longer real-time bilingual translation output designed to wrap across three full lines while a connection degraded warning banner is also visible below the captions so we verify dynamic non-clipping height growth.",
            languageCode: "en",
            finished: false
        ))))
        await Task.yield()

        hud.syncVisibility()
        let longCaptionHeight = panel.frame.height
        #expect(model.hudPresentationMode == .liveCaption)
        #expect(hud.panel === panel)
        #expect(panel.frame.width <= SonloDesignTokens.hudMaxWidth)
        #expect(longCaptionHeight > shortCaptionHeight)
        #expect(panel.frame.height == max(ceil(contentView.fittingSize.height), 28))

        model.stopSession()
        hud.syncVisibility()
        #expect(panel.isVisible == false)
    }
}
