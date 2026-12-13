import AppKit
import Foundation
import Testing
@testable import SonloMacCore

@Suite("UI Lifecycle & Window Reuse", .serialized)
struct UILifecycleTests {
    @MainActor
    private func makeIsolatedModel(
        apiKey: String? = "test-key",
        micState: MicrophoneAuthorizationState = .authorized
    ) -> (AppModel, EphemeralUserDefaults, FakeEngineClient, FakeMicrophonePermissionProvider) {
        let ephemeral = EphemeralUserDefaults()
        let engine = FakeEngineClient()
        let mic = FakeMicrophonePermissionProvider(state: micState)
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: apiKey),
            microphonePermissionProvider: mic,
            hotkeyController: FakeHotkeyController(),
            engineClient: engine
        )
        return (model, ephemeral, engine, mic)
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
        let (model, ephemeral, _, _) = makeIsolatedModel()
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

        let secondWindow = controller.openSettings(section: .permissionsAndDevices)
        #expect(secondWindow === firstWindow)
        #expect(model.selectedSection == .permissionsAndDevices)
        #expect(activationCount == 2)

        try #require(firstWindow.isReleasedWhenClosed == false)
        firstWindow.close()
        let reopenedWindow = controller.openSettings(section: .overview)
        #expect(reopenedWindow === firstWindow)
        #expect(model.selectedSection == .overview)
        #expect(activationCount == 3)
        reopenedWindow.close()
    }

    @MainActor
    @Test func appCoordinatorLaunchesQuietlyAndReopenOpensReusableSettingsWindow() {
        let (model, ephemeral, engine, mic) = makeIsolatedModel()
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
    @Test func menuBarControllerProvidesRequiredItemsAndShortcuts() {
        let (model, ephemeral, _, _) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        var openedSettings = 0
        var quitCalled = 0
        let menuController = MenuBarController(
            model: model,
            onOpenSettings: { openedSettings += 1 },
            onQuit: { quitCalled += 1 }
        )

        menuController.rebuildMenu()
        let items = menuController.menu.items
        #expect(items.count >= 5)

        let settingsItem = items.first { $0.keyEquivalent == "," }
        #expect(settingsItem != nil)
        #expect(settingsItem?.title.contains("设置") == true)

        let languageItem = items.first { $0.hasSubmenu }
        #expect(languageItem != nil)
        #expect((languageItem?.submenu?.items.count ?? 0) >= 5)

        let quitItem = items.first { $0.keyEquivalent == "q" }
        #expect(quitItem != nil)

        if let target = settingsItem?.target, let action = settingsItem?.action {
            _ = target.perform(action, with: settingsItem)
        }
        #expect(openedSettings == 1)
        #expect(quitCalled == 0)
    }

    @MainActor
    @Test func floatingHUDUsesSingleNonActivatingPanel() async throws {
        let (model, ephemeral, engine, _) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        let hud = FloatingHUDController(model: model)
        hud.syncVisibility()
        #expect(hud.panel == nil)

        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        hud.syncVisibility()
        let firstPanel = hud.panel
        #expect(firstPanel != nil)
        #expect(firstPanel?.styleMask.contains(.nonactivatingPanel) == true)
        #expect(firstPanel?.isVisible == true)

        hud.syncVisibility()
        #expect(hud.panel === firstPanel)

        model.stopSession()
        hud.syncVisibility()
        #expect(hud.panel?.isVisible == false)
    }

    @MainActor
    @Test func mainMenuProvidesStandardEditWindowAndAppShortcuts() throws {
        let previousMainMenu = NSApplication.shared.mainMenu
        NSApplication.shared.mainMenu = nil
        defer { NSApplication.shared.mainMenu = previousMainMenu }

        let (model, ephemeral, _, _) = makeIsolatedModel()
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
    @Test func menuStartRedirectsToSettingsWhenMissingMicPermissionOrAPIKey() throws {
        // Case 1: Missing mic permission (.notDetermined) -> opens .permissionsAndDevices, no mic request, no start.
        do {
            let (model, ephemeral, engine, mic) = makeIsolatedModel(apiKey: "test-key", micState: .notDetermined)
            defer { ephemeral.cleanup() }

            var activationCount = 0
            let coordinator = AppCoordinator(
                model: model,
                lifecycleMonitor: FakeLifecycleMonitor(),
                activateApplication: { activationCount += 1 },
                installStatusItemOnLaunch: false
            )
            defer { coordinator.settingsWindowController.window?.close() }

            let startItem = try #require(
                coordinator.menuBarController.menu.items.first { $0.title == "启动翻译会话" }
            )
            let target = try #require(startItem.target)
            let action = try #require(startItem.action)
            _ = target.perform(action, with: startItem)

            #expect(coordinator.settingsWindowController.window != nil)
            #expect(coordinator.settingsWindowController.window?.isVisible == true)
            #expect(activationCount == 1)
            #expect(model.selectedSection == .permissionsAndDevices)
            #expect(mic.requestCallCount == 0)
            #expect(engine.snapshotState().sessions.isEmpty)
            #expect(model.isSessionRunning == false)
        }

        // Case 2: Denied mic permission (.denied) -> opens .permissionsAndDevices, no mic request, no start.
        do {
            let (model, ephemeral, engine, mic) = makeIsolatedModel(apiKey: "test-key", micState: .denied)
            defer { ephemeral.cleanup() }

            var activationCount = 0
            let coordinator = AppCoordinator(
                model: model,
                lifecycleMonitor: FakeLifecycleMonitor(),
                activateApplication: { activationCount += 1 },
                installStatusItemOnLaunch: false
            )
            defer { coordinator.settingsWindowController.window?.close() }

            let startItem = try #require(
                coordinator.menuBarController.menu.items.first { $0.title == "启动翻译会话" }
            )
            _ = startItem.target?.perform(startItem.action, with: startItem)

            #expect(coordinator.settingsWindowController.window != nil)
            #expect(activationCount == 1)
            #expect(model.selectedSection == .permissionsAndDevices)
            #expect(mic.requestCallCount == 0)
            #expect(engine.snapshotState().sessions.isEmpty)
            #expect(model.isSessionRunning == false)
        }

        // Case 3: Authorized mic, missing API key -> opens .apiKey, no mic request, no start.
        do {
            let (model, ephemeral, engine, mic) = makeIsolatedModel(apiKey: nil, micState: .authorized)
            defer { ephemeral.cleanup() }

            var activationCount = 0
            let coordinator = AppCoordinator(
                model: model,
                lifecycleMonitor: FakeLifecycleMonitor(),
                activateApplication: { activationCount += 1 },
                installStatusItemOnLaunch: false
            )
            defer { coordinator.settingsWindowController.window?.close() }

            let startItem = try #require(
                coordinator.menuBarController.menu.items.first { $0.title == "启动翻译会话" }
            )
            _ = startItem.target?.perform(startItem.action, with: startItem)

            #expect(coordinator.settingsWindowController.window != nil)
            #expect(coordinator.settingsWindowController.window?.isVisible == true)
            #expect(activationCount == 1)
            #expect(model.selectedSection == .apiKey)
            #expect(mic.requestCallCount == 0)
            #expect(engine.snapshotState().sessions.isEmpty)
            #expect(model.isSessionRunning == false)
        }

        // Case 4 (paired positive): Authorized mic + API key -> starts session without opening settings, then stops cleanly.
        do {
            let (model, ephemeral, engine, mic) = makeIsolatedModel(apiKey: "test-key", micState: .authorized)
            defer { ephemeral.cleanup() }

            var activationCount = 0
            let coordinator = AppCoordinator(
                model: model,
                lifecycleMonitor: FakeLifecycleMonitor(),
                activateApplication: { activationCount += 1 },
                installStatusItemOnLaunch: false
            )

            let startItem = try #require(
                coordinator.menuBarController.menu.items.first { $0.title == "启动翻译会话" }
            )
            _ = startItem.target?.perform(startItem.action, with: startItem)

            #expect(model.isSessionRunning == true)
            #expect(engine.snapshotState().sessions.count == 1)
            #expect(coordinator.settingsWindowController.window == nil)
            #expect(activationCount == 0)
            #expect(mic.requestCallCount == 0)

            coordinator.menuBarController.rebuildMenu()
            let stopItem = try #require(
                coordinator.menuBarController.menu.items.first { $0.title == "停止翻译会话" }
            )
            _ = stopItem.target?.perform(stopItem.action, with: stopItem)
            #expect(model.isSessionRunning == false)
            #expect(coordinator.settingsWindowController.window == nil)
        }
    }

    @MainActor
    @Test func settingsWindowQueriesDevicesWhenOpenedAndRestoredFromMinimized() async throws {
        let (model, ephemeral, engine, mic) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        let controller = SettingsWindowController(
            model: model,
            activateApplication: {}
        )

        #expect(engine.snapshotState().queryCount == 0)
        #expect(model.deviceSnapshot == nil)

        // Opening settings must query devices and populate deviceSnapshot.
        let window = controller.openSettings(section: .permissionsAndDevices)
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
        _ = controller.openSettings(section: .audioAndLanguage)
        await waitForCondition { engine.snapshotState().queryCount >= 3 && model.physicalMics.count == 3 }
        #expect(engine.snapshotState().queryCount == 3)
        #expect(model.virtualMicReady == true)
        #expect(model.physicalMics.count == 3)
    }
}
