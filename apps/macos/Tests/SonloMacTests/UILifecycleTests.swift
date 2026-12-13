import AppKit
import Foundation
import Testing
@testable import SonloMacCore

@Suite("UI Lifecycle & Window Reuse", .serialized)
struct UILifecycleTests {
    @MainActor
    private func makeIsolatedModel() -> (AppModel, EphemeralUserDefaults, FakeEngineClient, FakeMicrophonePermissionProvider) {
        let ephemeral = EphemeralUserDefaults()
        let engine = FakeEngineClient()
        let mic = FakeMicrophonePermissionProvider(state: .authorized)
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "test-key"),
            microphonePermissionProvider: mic,
            hotkeyController: FakeHotkeyController(),
            engineClient: engine
        )
        return (model, ephemeral, engine, mic)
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

        // Trigger settings action cleanly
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
}
