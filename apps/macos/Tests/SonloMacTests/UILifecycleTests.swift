import AppKit
import Foundation
import SwiftUI
import Testing
@testable import SonloMacCore

@Suite("UI Lifecycle & Window Reuse", .serialized)
struct UILifecycleTests {
    @Test func settingsHeadingUsesSemanticHeadlineFont() throws {
        let package = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let view = package.appendingPathComponent("Sources/SonloMacCore/UI/Settings/SettingsRootView.swift")
        let source = try String(contentsOf: view, encoding: .utf8)
        let heading = try #require(source.range(of: "Text(model.selectedSection.title)"))
        let modifiers = source[heading.upperBound...].prefix { $0 != "}" }
        #expect(modifiers.trimmingCharacters(in: .whitespacesAndNewlines).hasPrefix(".font(.headline)"))
    }

    @MainActor
    private final class SidebarFocus {
        var rows: [SettingsSection] = []
    }

    @MainActor
    @Test func settingsSidebarClickMovesFocusFromGeneral() async throws {
        let (model, ephemeral, _, _, _) = makeIsolatedModel()
        model.voicePage = VoicePageState(catalog: GeminiVoiceCatalog { _ in Data("{}".utf8) })
        defer { ephemeral.cleanup() }
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let window = controller.openSettings(section: .general)
        defer { window.close() }
        let original = try #require(window.contentView as? NSHostingView<SettingsRootView>)
        let focus = SidebarFocus()
        let content = original.rootView.overlayPreferenceValue(SettingsFocusedRows.self) { rows in
            Color.clear.allowsHitTesting(false)
                .onChange(of: rows, initial: true) { _, value in focus.rows = value }
        }
        let host = NSHostingView(rootView: content)
        host.safeAreaRegions = original.safeAreaRegions
        host.sizingOptions = original.sizingOptions
        window.orderOut(nil)
        window.contentView = host
        window.makeKeyAndOrderFront(nil)
        await layout(window)

        let rows = SettingsSection.allCases.enumerated().map { index, section in
            (section, NSPoint(x: 65, y: host.bounds.height - 70 - CGFloat(index) * 40))
        }
        func focusedFrame() -> NSRect? {
            guard let focused = window.firstResponder as? NSView else { return nil }
            return focused.convert(focused.bounds, to: nil)
        }
        func matchesFocus(_ frame: NSRect) -> Bool {
            let covered = rows.filter { frame.contains($0.1) }.map { $0.0 }
            if #available(macOS 26.0, *) { return covered == focus.rows }
            guard covered.count > 1 else { return covered == focus.rows }
            return focus.rows.count == 1 && covered.contains(focus.rows[0])
        }
        func requireFocus(_ section: SettingsSection) async throws {
            await layout(window) { focus.rows == [section] && focusedFrame().map(matchesFocus) == true }
            try #require(focus.rows == [section])
            let frame = try #require(focusedFrame())
            try #require(matchesFocus(frame), "Responder \(frame) disagrees with SwiftUI focus \(focus.rows)")
        }
        try await requireFocus(.general)

        for (section, point) in rows where section == .audio || section == .apiKey {
            try clickControl(in: window, point: point)
            try await requireFocus(section)
            #expect(model.selectedSection == section)
        }

        window.selectPreviousKeyView(nil)
        if #available(macOS 26.0, *) {
            try await requireFocus(.audio)
        } else {
            await layout(window) {
                !focus.rows.contains(.apiKey) && focusedFrame().map(matchesFocus) == true
            }
            let frame = try #require(focusedFrame())
            try #require(!focus.rows.contains(.apiKey) && matchesFocus(frame))
        }
        let previous = try #require(focusedFrame())
        let previousRows = focus.rows
        #expect(model.selectedSection == .apiKey)
        await model.refreshDevices()
        await layout(window)
        #expect(focusedFrame() == previous)
        #expect(focus.rows == previousRows)
        #expect(model.selectedSection == .apiKey)
        #expect(controller.openSettings() === window)
        try await requireFocus(.apiKey)

        let voice = try #require(SettingsSection.allCases.first { $0.title == "音色选择" })
        controller.openSettings(section: voice)
        try await requireFocus(voice)
        window.close()
        #expect(controller.openSettings() === window)
        try await requireFocus(voice)
        #expect(model.selectedSection == voice)
    }

    @MainActor
    private func makeIsolatedModel(
        apiKey: String? = "test-key",
        store: InMemoryKeychainStore? = nil,
        micState: MicrophoneAuthorizationState = .authorized,
        hotkeySucceeds: Bool = true,
        fnPermission: FakeModifierMonitoringPermissionProvider? = nil,
        checker: FakeHotkeyConflictChecker = FakeHotkeyConflictChecker()
    ) -> (AppModel, EphemeralUserDefaults, FakeEngineClient, FakeMicrophonePermissionProvider, FakeHotkeyController) {
        let ephemeral = EphemeralUserDefaults()
        let engine = FakeEngineClient()
        let mic = FakeMicrophonePermissionProvider(state: micState)
        let hotkey = FakeHotkeyController()
        hotkey.shouldSucceed = hotkeySucceeds
        let permission = fnPermission ?? FakeModifierMonitoringPermissionProvider()
        if fnPermission == nil { permission.authorized = true }
        hotkey.fnPermission = permission
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
            keychainStore: store ?? InMemoryKeychainStore(initialKey: apiKey),
            microphonePermissionProvider: mic,
            hotkeyController: hotkey,
            hotkeyConflictChecker: checker,
            modifierPermissionProvider: permission,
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
        identifier: NSUserInterfaceItemIdentifier
    ) -> NSMenuItem? {
        for item in menu.items {
            if item.identifier == identifier {
                return item
            }
            if let submenu = item.submenu,
               let match = findMenuItem(in: submenu, identifier: identifier)
            {
                return match
            }
        }
        return nil
    }

    private func triggerMenuItem(
        in menu: NSMenu,
        identifier: NSUserInterfaceItemIdentifier
    ) throws {
        let index = try #require(menu.items.firstIndex { $0.identifier == identifier })
        menu.performActionForItem(at: index)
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
        type: NSEvent.EventType = .keyDown,
        characters: String,
        charactersIgnoringModifiers: String? = nil,
        modifiers: NSEvent.ModifierFlags,
        keyCode: UInt16 = 0
    ) throws -> NSEvent {
        try #require(
            NSEvent.keyEvent(
                with: type,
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
        #expect(firstWindow.toolbar == nil)
        #expect(firstWindow.styleMask.contains(.fullSizeContentView))
        #expect(firstWindow.titlebarAppearsTransparent)
        #expect(firstWindow.frame.size == NSSize(width: 820, height: 600))
        #expect(firstWindow.minSize == NSSize(width: 700, height: 460))
        #expect(SettingsSection.allCases.map(\.title) == ["通用", "音频", "模型", "音色选择"])
        #expect(firstWindow.title == "模型")

        let secondWindow = controller.openSettings(section: .audio)
        #expect(secondWindow === firstWindow)
        #expect(model.selectedSection == .audio)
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
        #expect(firstWindow.title == "通用")
        #expect(activationCount == 3)
        reopenedWindow.close()
    }

    @MainActor
    @Test func settingsWindowKeepsSizesAfterLayoutAcrossSections() async {
        let (model, ephemeral, _, _, _) = makeIsolatedModel()
        model.voicePage = VoicePageState(catalog: GeminiVoiceCatalog { _ in Data("{}".utf8) })
        defer { ephemeral.cleanup() }
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let window = controller.openSettings(section: .general)
        defer { window.close() }

        for section in SettingsSection.allCases {
            model.selectedSection = section
            window.layoutIfNeeded()
            window.displayIfNeeded()
            await withCheckedContinuation { continuation in
                RunLoop.main.perform { continuation.resume() }
            }
            #expect(window.frame.size == NSSize(width: 820, height: 600))
            #expect(window.minSize == NSSize(width: 700, height: 460))
            #expect(window.contentMinSize == NSSize(width: 700, height: 460))
        }
    }

    @MainActor
    @Test func settingsFormUsesFullDetailWidthBeforeNativeGroupInsets() throws {
        let (model, ephemeral, _, _, _) = makeIsolatedModel()
        defer { ephemeral.cleanup() }
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let window = controller.openSettings(section: .general)
        defer { window.close() }
        let root = try #require(window.contentView)
        root.layoutSubtreeIfNeeded()

        func findScrollView(_ view: NSView) -> NSScrollView? {
            if let scroll = view as? NSScrollView { return scroll }
            for child in view.subviews {
                if let scroll = findScrollView(child) { return scroll }
            }
            return nil
        }

        let scroll = try #require(findScrollView(root))
        let document = try #require(scroll.documentView)
        let frame = document.convert(document.bounds, to: root)
        #expect((190...206).contains(frame.minX))
        #expect(abs(frame.maxX - root.bounds.maxX) <= 1)
    }

    @MainActor
    @Test func settingsSelectionSyncsTitleAndEditorClosesWithItsParent() async throws {
        let (model, ephemeral, _, _, _) = makeIsolatedModel()
        defer { ephemeral.cleanup() }
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let parent = controller.openSettings(section: .general)
        defer { parent.close() }
        model.selectedSection = .apiKey
        await waitForCondition { parent.title == "模型" }
        #expect(parent.title == "模型")

        let editor = controller.openAPIKeyWindow()
        try #require(editor.isVisible)
        #expect(editor !== parent)
        #expect(editor.sheetParent == nil)
        #expect(editor.styleMask.contains(.closable))
        controller.uiState.draftAPIKey = "draft"
        #expect(controller.openAPIKeyWindow() === editor)
        #expect(controller.uiState.draftAPIKey == "draft")
        editor.performClose(nil)
        #expect(!editor.isVisible)
        #expect(parent.isVisible)
        #expect(controller.uiState.draftAPIKey.isEmpty)

        let cancelled = controller.openAPIKeyWindow()
        controller.uiState.draftAPIKey = "discard"
        cancelled.cancelOperation(nil)
        #expect(!cancelled.isVisible)
        #expect(controller.uiState.draftAPIKey.isEmpty)

        let reopened = controller.openAPIKeyWindow()
        controller.uiState.draftAPIKey = "new draft"
        parent.performClose(nil)
        #expect(!reopened.isVisible)
        #expect(controller.uiState.draftAPIKey.isEmpty)
    }

    @MainActor
    @Test(arguments: [false, true])
    func keyEditorRejectsBlankAndRetainsDraftUntilRetrySucceeds(replacing: Bool) throws {
        let original: String? = replacing ? "old" : nil
        let store = InMemoryKeychainStore(initialKey: original)
        let (model, ephemeral, _, _, _) = makeIsolatedModel(store: store)
        defer { ephemeral.cleanup() }
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let parent = controller.openSettings(section: .apiKey)
        defer { parent.close() }
        let editor = controller.openAPIKeyWindow()
        let state = controller.uiState
        #expect(!state.canSaveDraft)
        state.draftAPIKey = "  \n "
        #expect(!state.canSaveDraft)
        controller.saveAPIKeyDraft()
        #expect(try store.loadAPIKey() == original)
        #expect(editor.isVisible)

        store.setWriteFailure(true)
        state.draftAPIKey = " new-value "
        #expect(state.canSaveDraft)
        controller.saveAPIKeyDraft()
        #expect(editor.isVisible)
        #expect(state.draftAPIKey == " new-value ")
        #expect(state.saveError?.isEmpty == false)
        #expect(state.saveError?.contains("new-value") == false)
        #expect(model.hasAPIKey == replacing)
        #expect(try store.loadAPIKey() == original)

        store.setWriteFailure(false)
        controller.saveAPIKeyDraft()
        #expect(try store.loadAPIKey() == "new-value")
        #expect(model.hasAPIKey)
        #expect(state.draftAPIKey.isEmpty)
        #expect(state.saveError == nil)
        #expect(!editor.isVisible)
        #expect(parent.isVisible)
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

        let settingsItem = try #require(findMenuItem(in: mainMenu, keyEquivalent: ",", modifiers: [.command]))
        #expect(settingsItem.action != nil)
        let cmdComma = try makeKeyEvent(characters: ",", modifiers: [.command])
        #expect(mainMenu.performKeyEquivalent(with: cmdComma) == true)
        let settingsWindow = try #require(coordinator.settingsWindowController.window)
        #expect(activationCount == 1)
        #expect(settingsWindow.isVisible == true)

        let closeItem = try #require(findMenuItem(in: mainMenu, keyEquivalent: "w", modifiers: [.command]))
        #expect(closeItem.action == #selector(NSWindow.performClose(_:)))
        #expect(closeItem.target == nil)
        _ = NSApplication.shared.sendAction(closeItem.action!, to: settingsWindow, from: closeItem)
        #expect(settingsWindow.isVisible == false)
        #expect(coordinator.settingsWindowController.window === settingsWindow)

        let quitItem = try #require(findMenuItem(in: mainMenu, keyEquivalent: "q", modifiers: [.command]))
        #expect(quitItem.action != nil)
    }

    @MainActor @Test func meetingMicrophoneStaysUnknownAcrossDriverRefreshes() async throws {
        let (model, ephemeral, engine, _, _) = makeIsolatedModel()
        defer { ephemeral.cleanup() }
        model.selectedSection = .audio
        let host = NSHostingView(rootView: SettingsRootView(model: model, openAPIKeyWindow: { _ in }))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 700, height: 800),
                              styleMask: .borderless, backing: .buffered, defer: false)
        window.contentView = host

        let guidance = "会议麦克风未知。请在会议应用的音频设置中核对麦克风。发送译音请选择「Sonlo Virtual Mic」。"
        let states: [(Bool?, String)] = [(nil, "待检测"), (false, "未就绪"), (true, "已就绪")]
        for (ready, status) in states {
            if let ready {
                engine.devicesResult = .success(FfiDeviceSnapshot(
                    platform: .macOs, physicalMics: [], virtualMicReady: ready, defaultMicLoopback: false,
                    outputRoute: .builtInSpeaker, aecCapability: .macOsVoiceProcessingIo
                ))
                await model.refreshDevices()
            }
            await layout(window)
            try #require(host.bounds.width == 700)
            var frames = controls(window)
            for (label, frame) in frames where label.hasPrefix("Sonlo Virtual Mic") {
                let fields = label.components(separatedBy: CharacterSet(charactersIn: ",，:：\n"))
                    .map { $0.trimmingCharacters(in: .whitespaces) }
                guard fields.first == "Sonlo Virtual Mic" else { continue }
                for (_, text) in states where fields.contains(text) {
                    frames[text] = frame
                }
            }
            #expect(frames[status] != nil, "缺少虚拟麦克风状态「\(status)」")
            for (_, other) in states where other != status {
                #expect(frames[other] == nil)
            }
            let hint = frames[guidance] ?? .zero
            #expect(hint.height > 20 && window.frame.contains(hint), "会议麦克风提示不可见或未换行（\(status)）")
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

        let window = controller.openSettings(section: .audio)
        defer { window.close() }

        await waitForCondition { engine.snapshotState().queryCount >= 1 && model.deviceSnapshot != nil }
        #expect(engine.snapshotState().queryCount == 1)
        #expect(model.virtualMicReady == true)
        #expect(model.physicalMics.count == 2)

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

    @MainActor
    @Test func menuBarReadyIdleLayoutUsesThreeMinimalistGroupsAndStatusSymbols() throws {
        let (model, ephemeral, engine, mic, hotkey) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        var checkUpdateCalls = 0
        var openedSections: [SettingsSection?] = []
        var quitCalls = 0
        let controller = MenuBarController(
            model: model,
            onOpenSettingsSection: { openedSections.append($0) },
            onCheckForUpdates: { checkUpdateCalls += 1 },
            onQuit: { quitCalls += 1 }
        )

        #expect(controller.menu.autoenablesItems == false)
        #expect(controller.menu.delegate === controller)
        #expect(mic.requestCallCount == 0)
        #expect(engine.snapshotState().sessions.isEmpty)

        let items = controller.menu.items
        try #require(items.count == 11)
        #expect(items[0].identifier == MenuBarItemIdentifier.statusHeader)
        #expect(items[0].isSectionHeader)
        #expect(items[0].title == "Sonlo · 未启动")
        #expect(items[1].identifier == MenuBarItemIdentifier.toggleSession)
        #expect(items[1].title == "启动翻译会话")
        #expect(items[2].isSeparatorItem)
        #expect(items[3].identifier == MenuBarItemIdentifier.configurationHeader)
        #expect(items[3].isSectionHeader)
        #expect(items[3].title == "翻译配置")
        #expect(items[4].identifier == MenuBarItemIdentifier.languageMenu)
        #expect(items[4].title == "翻译至英语")
        #expect(items[5].identifier == MenuBarItemIdentifier.modelMenu)
        #expect(items[5].title == "翻译服务：Gemini Live")
        #expect(items[6].identifier == MenuBarItemIdentifier.microphoneMenu)
        #expect(items[6].title == "麦克风：跟随系统默认")
        for item in items[4...6] {
            #expect(item.submenu != nil)
        }
        #expect(items[7].isSeparatorItem)
        #expect(items[8].identifier == MenuBarItemIdentifier.openSettings)
        #expect(items[8].title == "打开 Sonlo…")
        #expect(items[8].keyEquivalent == ",")
        #expect(items[8].keyEquivalentModifierMask == [.command])
        #expect(items[9].identifier == MenuBarItemIdentifier.checkForUpdates)
        #expect(items[9].title == "检查更新…")
        #expect(items[10].identifier == MenuBarItemIdentifier.quit)
        #expect(items[10].title == "退出 Sonlo")
        #expect(items[10].keyEquivalent == "q")
        #expect(items[10].keyEquivalentModifierMask == [.command])
        #expect(items[10].image == nil)
        for index in [1, 4, 5, 6, 8, 9] {
            #expect(items[index].image?.isTemplate == true)
        }

        let forbiddenTitles = ["扬声器监听", "待机时隐藏悬浮窗", "版本", "v0.", "⌥", "⌃"]
        for item in items {
            for forbidden in forbiddenTitles {
                #expect(!item.title.contains(forbidden))
            }
        }

        try triggerMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.checkForUpdates)
        #expect(checkUpdateCalls == 1)
        #expect(openedSections.isEmpty)
        #expect(model.isSessionRunning == false)
        #expect(quitCalls == 0)

        try triggerMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.openSettings)
        #expect(openedSections == [nil])

        let idlePresentation = MenuBarPresentation.make(from: model)
        #expect(idlePresentation.primarySessionSymbolName == "play.fill")
        #expect(idlePresentation.statusSymbolName == "waveform")
        #expect(idlePresentation.primarySessionTitle == "启动翻译会话")

        model.startSession()
        let activePresentation = MenuBarPresentation.make(from: model)
        #expect(activePresentation.primarySessionSymbolName == "stop.fill")
        #expect(activePresentation.statusSymbolName == "waveform.circle.fill")
        #expect(activePresentation.primarySessionTitle == "停止翻译会话")

        hotkey.simulatePress()
        let speakingPresentation = MenuBarPresentation.make(from: model)
        #expect(speakingPresentation.statusSymbolName == "waveform.badge.mic")
    }

    @MainActor
    @Test func menuBarInstallStatusItemIsIdempotentAndQuietLaunchInstallsStatusItemOnly() throws {
        _ = NSApplication.shared
        let previousMainMenu = NSApplication.shared.mainMenu
        defer { NSApplication.shared.mainMenu = previousMainMenu }

        do {
            let (model, ephemeral, _, _, _) = makeIsolatedModel()
            defer { ephemeral.cleanup() }

            let controller = MenuBarController(
                model: model,
                onOpenSettingsSection: { _ in },
                onCheckForUpdates: {},
                onQuit: {}
            )
            defer {
                if let item = controller.statusItem {
                    NSStatusBar.system.removeStatusItem(item)
                }
            }

            #expect(controller.statusItem == nil)
            controller.installStatusItem()

            let installedItem = try #require(controller.statusItem)
            #expect(installedItem.menu === controller.menu)
            #expect(installedItem.button?.image != nil)
            #expect(installedItem.button?.toolTip == "Sonlo · 未启动 · 翻译至英语")

            controller.installStatusItem()
            #expect(controller.statusItem === installedItem)
        }

        do {
            let (model, ephemeral, engine, mic, _) = makeIsolatedModel(
                apiKey: nil,
                micState: .notDetermined
            )
            defer { ephemeral.cleanup() }

            let lifecycle = FakeLifecycleMonitor()
            let coordinator = AppCoordinator(
                model: model,
                lifecycleMonitor: lifecycle,
                activateApplication: {},
                onCheckForUpdates: {},
                installStatusItemOnLaunch: true
            )
            defer {
                if let item = coordinator.menuBarController.statusItem {
                    NSStatusBar.system.removeStatusItem(item)
                }
                coordinator.settingsWindowController.window?.close()
            }

            coordinator.applicationDidFinishLaunching(
                Notification(name: NSApplication.didFinishLaunchingNotification)
            )

            let installedItem = try #require(coordinator.menuBarController.statusItem)
            #expect(installedItem.menu === coordinator.menuBarController.menu)
            #expect(installedItem.button?.image != nil)
            #expect(installedItem.button?.toolTip == "Sonlo · 待完成配置 · 翻译至英语")
            #expect(coordinator.settingsWindowController.window == nil)
            #expect(mic.requestCallCount == 0)
            #expect(engine.snapshotState().sessions.isEmpty)
            #expect(lifecycle.started == true)
        }
    }

    @MainActor
    @Test func openMenuSeparatesConfirmedInputFromPreferredInput() async throws {
        let (model, defaults, engine, _, _) = makeIsolatedModel()
        defer { defaults.cleanup() }
        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        await model.refreshDevices()
        model.selectMicrophone(uid: "mic-2")
        let controller = MenuBarController(model: model, onOpenSettingsSection: { _ in })
        let menu = controller.menu
        controller.menuWillOpen(menu)
        defer { controller.menuDidClose(menu) }
        let mic = try #require(findMenuItem(in: menu, identifier: MenuBarItemIdentifier.microphoneMenu))
        let options = try #require(mic.submenu).items
        let wire = """
        {"SessionReady":{"target_lang":"ja","route":"virtual","aec_status":"active",
        "confirmed":{"pipeline":"live-translate","model_id":"models/test","input_device":"Mic A",
        "monitor_speakers":true,"voice_name":"Kore"}}}
        """
        session.emit(.message(try EngineProtocolCodec.decodeLine(Data(wire.utf8))))
        await waitForCondition { menu.items.contains { $0.title.contains("Mic A") } }
        let active = try #require(menu.items.first { $0.title.contains("Mic A") })
        for value in ["当前", "Gemini Live Translate", "日语", "监听开", "Kore"] {
            #expect(active.title.contains(value))
        }
        #expect(mic.title.contains("USB Studio Mic") && !active.title.contains("USB Studio Mic"))
        #expect(mic.submenu?.items.elementsEqual(options, by: { $0 === $1 }) == true)
        model.stopSession()
        await waitForCondition { !active.title.contains("Mic A") }
        #expect(!active.title.contains("Mic A"))
    }

    @MainActor
    @Test func openMenuTracksStatusAndLanguageWithoutReplacingUnchangedOptions() async throws {
        let (model, ephemeral, engine, mic, _) = makeIsolatedModel(micState: .notDetermined)
        defer { ephemeral.cleanup() }
        let controller = MenuBarController(model: model, onOpenSettingsSection: { _ in })
        controller.installStatusItem()
        let statusItem = try #require(controller.statusItem)
        defer { NSStatusBar.system.removeStatusItem(statusItem) }
        let button = try #require(statusItem.button)
        let menu = controller.menu
        controller.menuWillOpen(menu)
        defer { controller.menuDidClose(menu) }
        let header = try #require(findMenuItem(in: menu, identifier: MenuBarItemIdentifier.statusHeader))
        let root = try #require(findMenuItem(in: menu, identifier: MenuBarItemIdentifier.languageMenu))
        let languages = try #require(root.submenu)
        let models = try #require(findMenuItem(in: menu, identifier: MenuBarItemIdentifier.modelMenu)?.submenu)
        let languageItems = languages.items
        let modelItems = models.items
        #expect(header.title == "Sonlo · 待完成配置")
        #expect(button.toolTip == "Sonlo · 待完成配置 · 翻译至英语")
        mic.state = .authorized
        model.refreshPermissionStatus()
        await waitForCondition { header.title == "Sonlo · 未启动" }
        #expect(header.title == "Sonlo · 未启动")
        #expect(button.toolTip == "Sonlo · 未启动 · 翻译至英语")
        #expect(languages.items.elementsEqual(languageItems, by: { $0 === $1 }))
        let ja = try #require(languages.item(withTitle: "日语 (ja)"))
        languages.performActionForItem(at: languages.index(of: ja))
        #expect(root.title == "翻译至日语")
        #expect(ja.state == .on)
        #expect(languages.item(withTitle: "英语 (en)")?.state == .off)
        #expect(languages.items.elementsEqual(languageItems, by: { $0 === $1 }))
        model.startSession()
        defer { model.stopSession() }
        await waitForCondition { header.title == "Sonlo · 连接中" }
        #expect(header.title == "Sonlo · 连接中")
        #expect(button.toolTip == "Sonlo · 连接中 · 翻译至日语")
        let session = try #require(engine.snapshotState().sessions.first)
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "ja"))))
        await waitForCondition { header.title == "Sonlo · 已就绪（静音）" }
        #expect(header.title == "Sonlo · 已就绪（静音）")
        #expect(button.toolTip == "Sonlo · 已就绪（静音） · 翻译至日语")
        #expect(languages.items.elementsEqual(languageItems, by: { $0 === $1 }))
        #expect(models.items.elementsEqual(modelItems, by: { $0 === $1 }))
        model.setTargetLanguage("th")
        await waitForCondition { root.title == "翻译至泰语" }
        #expect(root.title == "翻译至泰语")
        #expect(languages.item(withTitle: "泰语 (th)")?.state == .on)
        languages.performActionForItem(at: 0)
        #expect(root.title == "翻译至英语")
        #expect(languages.item(withTitle: "泰语 (th)") == nil)
    }

    @MainActor
    @Test func menuBarDelegateRebuildsInMenuNeedsUpdateAndAvoidsStructuralMutationInOpenAndClose() async throws {
        let (model, ephemeral, engine, mic, _) = makeIsolatedModel(
            apiKey: "test-key",
            micState: .notDetermined
        )
        defer { ephemeral.cleanup() }

        let controller = MenuBarController(
            model: model,
            onOpenSettingsSection: { _ in },
            onCheckForUpdates: {},
            onQuit: {}
        )

        #expect(controller.responds(to: #selector(NSMenuDelegate.menuNeedsUpdate(_:))) == true)
        #expect(findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.prerequisite(.microphonePermission)) != nil)
        #expect(engine.snapshotState().queryCount == 0)

        let unrelatedMenu = NSMenu(title: "other")
        mic.state = .authorized
        (controller as NSMenuDelegate).menuNeedsUpdate?(unrelatedMenu)
        #expect(model.microphonePermission == .notDetermined)
        #expect(engine.snapshotState().queryCount == 0)

        (controller as NSMenuDelegate).menuNeedsUpdate?(controller.menu)
        #expect(model.microphonePermission == .authorized)
        #expect(mic.requestCallCount == 0)
        #expect(findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.prerequisite(.microphonePermission)) == nil)

        let itemsBeforeOpen = controller.menu.items
        #expect(!itemsBeforeOpen.isEmpty)

        controller.menuWillOpen(controller.menu)
        #expect(controller.isMenuOpen == true)
        let itemsAfterOpen = controller.menu.items
        #expect(itemsAfterOpen.count == itemsBeforeOpen.count)
        for (before, after) in zip(itemsBeforeOpen, itemsAfterOpen) {
            #expect(before === after)
        }

        await waitForCondition {
            engine.snapshotState().queryCount >= 1
                && findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.microphoneMenu)?.title
                    == "麦克风：MacBook Pro Microphone（默认）"
        }
        #expect(engine.snapshotState().queryCount == 1)

        model.startSession()
        for _ in 0..<10 {
            await Task.yield()
        }

        let itemsBeforeClose = controller.menu.items
        #expect(itemsBeforeClose.count == itemsBeforeOpen.count)
        for (before, after) in zip(itemsBeforeOpen, itemsBeforeClose) {
            #expect(before === after)
        }
        #expect(findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.toggleSession)?.title == "启动翻译会话")

        controller.menuDidClose(controller.menu)
        #expect(controller.isMenuOpen == false)
        let itemsImmediatelyAfterClose = controller.menu.items
        #expect(itemsImmediatelyAfterClose.count == itemsBeforeClose.count)
        for (before, after) in zip(itemsBeforeClose, itemsImmediatelyAfterClose) {
            #expect(before === after)
        }

        await waitForCondition {
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.toggleSession)?.title == "停止翻译会话"
        }
        let toggleItemAfterClose = try #require(
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.toggleSession)
        )
        #expect(toggleItemAfterClose.title == "停止翻译会话")

        model.stopSession()
    }

    @MainActor
    @Test func menuBarOpenRefreshesPermissionsAndUpdatesMicrophoneSubmenuInPlace() async throws {
        let (model, ephemeral, engine, mic, _) = makeIsolatedModel(micState: .notDetermined)
        defer { ephemeral.cleanup() }

        let controller = MenuBarController(
            model: model,
            onOpenSettingsSection: { _ in },
            onCheckForUpdates: {},
            onQuit: {}
        )

        let unrelatedSubmenu = NSMenu(title: "other")
        (controller as NSMenuDelegate).menuNeedsUpdate?(unrelatedSubmenu)
        controller.menuWillOpen(unrelatedSubmenu)
        #expect(controller.isMenuOpen == false)
        #expect(engine.snapshotState().queryCount == 0)

        mic.state = .authorized
        (controller as NSMenuDelegate).menuNeedsUpdate?(controller.menu)
        controller.menuWillOpen(controller.menu)
        #expect(controller.isMenuOpen == true)
        #expect(model.microphonePermission == .authorized)
        #expect(mic.requestCallCount == 0)

        let micItemBeforeRefresh = try #require(
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.microphoneMenu)
        )
        let micSubmenuBeforeRefresh = try #require(micItemBeforeRefresh.submenu)

        await waitForCondition {
            engine.snapshotState().queryCount >= 1
                && micItemBeforeRefresh.title == "麦克风：MacBook Pro Microphone（默认）"
        }

        let micItemAfterRefresh = try #require(
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.microphoneMenu)
        )
        #expect(micItemAfterRefresh === micItemBeforeRefresh)
        #expect(micItemAfterRefresh.submenu === micSubmenuBeforeRefresh)
        #expect(micItemAfterRefresh.title == "麦克风：MacBook Pro Microphone（默认）")

        let submenuTitles = micSubmenuBeforeRefresh.items.filter { !$0.isSeparatorItem }.map(\.title)
        #expect(submenuTitles == [
            "跟随系统默认麦克风",
            "MacBook Pro Microphone（默认）",
            "USB Studio Mic",
            "刷新设备列表",
        ])

        controller.menuDidClose(unrelatedSubmenu)
        #expect(controller.isMenuOpen == true)

        controller.menuDidClose(controller.menu)
        #expect(controller.isMenuOpen == false)
    }

    @MainActor
    @Test func menuBarOpenPreservesMicrophoneSubmenuItemIdentityOnUnrelatedStateChanges() async throws {
        _ = NSApplication.shared
        let (model, ephemeral, engine, _, hotkey) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        let controller = MenuBarController(
            model: model,
            onOpenSettingsSection: { _ in },
            onCheckForUpdates: {},
            onQuit: {}
        )

        (controller as NSMenuDelegate).menuNeedsUpdate?(controller.menu)
        controller.menuWillOpen(controller.menu)
        #expect(controller.isMenuOpen == true)

        let micMenuItem = try #require(
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.microphoneMenu)
        )
        let micSubmenu = try #require(micMenuItem.submenu)

        await waitForCondition {
            engine.snapshotState().queryCount >= 1
                && micMenuItem.title == "麦克风：MacBook Pro Microphone（默认）"
        }

        let itemsBeforeUnrelatedChanges = micSubmenu.items
        #expect(!itemsBeforeUnrelatedChanges.isEmpty)

        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        hotkey.simulatePress()

        await waitForCondition {
            model.isSessionRunning && model.statusLabel == "已就绪（静音）" && model.isPTTPressed
        }
        for _ in 0..<10 {
            await Task.yield()
        }

        #expect(controller.isMenuOpen == true)
        #expect(micMenuItem.title == "麦克风：MacBook Pro Microphone（默认）")
        let itemsAfterUnrelatedChanges = micSubmenu.items
        #expect(itemsAfterUnrelatedChanges.count == itemsBeforeUnrelatedChanges.count)
        for (before, after) in zip(itemsBeforeUnrelatedChanges, itemsAfterUnrelatedChanges) {
            #expect(before === after)
        }

        model.selectMicrophone(uid: "mic-2")
        #expect(model.selectedInputDeviceName == nil)
        #expect(micSubmenu.items[0].isEnabled == false)
        #expect(micSubmenu.items[2].isEnabled == false)
        micSubmenu.performActionForItem(at: 2)
        #expect(model.inputDeviceSelection == .systemDefault)
        hotkey.simulateRelease()
        model.selectMicrophone(uid: "mic-2")
        await waitForCondition {
            micMenuItem.title == "麦克风：USB Studio Mic"
        }
        let selectedUSBItem = try #require(
            micSubmenu.items.first { ($0.representedObject as? String) == "mic-2" }
        )
        #expect(selectedUSBItem.state == .on)
        hotkey.simulatePress()
        #expect(model.isPTTPressed && model.needsSessionRestart)
        hotkey.simulateRelease()
        #expect(micMenuItem.submenu === micSubmenu)
        #expect(micSubmenu.items.count == itemsBeforeUnrelatedChanges.count)
        for (before, after) in zip(itemsBeforeUnrelatedChanges, micSubmenu.items) {
            #expect(before === after)
            if after !== selectedUSBItem {
                #expect(after.state == .off)
            }
        }

        controller.menuDidClose(controller.menu)
        #expect(controller.isMenuOpen == false)
    }

    @MainActor
    @Test func menuBarStartRoutesMissingPrerequisitesAndChecklistItemsOpenMatchingPages() throws {
        do {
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
                onCheckForUpdates: {},
                installStatusItemOnLaunch: false
            )
            defer { coordinator.settingsWindowController.window?.close() }

            let menu = coordinator.menuBarController.menu
            let expectedItems: [(SetupPrerequisite, String, SettingsSection)] = [
                (.microphonePermission, "待完成：麦克风权限…", .audio),
                (.apiKey, "待完成：Gemini API 密钥…", .apiKey),
                (.hotkey, "待完成：按住说话快捷键…", .general),
            ]

            for (index, entry) in expectedItems.enumerated() {
                let (prereq, expectedTitle, expectedSection) = entry
                let item = try #require(findMenuItem(in: menu, identifier: MenuBarItemIdentifier.prerequisite(prereq)))
                #expect(item.image?.isTemplate == true)
                #expect(item.title == expectedTitle)

                try triggerMenuItem(in: menu, identifier: MenuBarItemIdentifier.prerequisite(prereq))

                let window = try #require(coordinator.settingsWindowController.window)
                #expect(window.isVisible == true)
                #expect(model.selectedSection == expectedSection)
                #expect(window.title == expectedSection.title)
                #expect(activationCount == index + 1)
            }

            try triggerMenuItem(in: menu, identifier: MenuBarItemIdentifier.toggleSession)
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
                onCheckForUpdates: {},
                installStatusItemOnLaunch: false
            )
            defer { coordinator.settingsWindowController.window?.close() }

            try triggerMenuItem(in: coordinator.menuBarController.menu, identifier: MenuBarItemIdentifier.toggleSession)
            let window = try #require(coordinator.settingsWindowController.window)
            #expect(window.isVisible == true)
            #expect(activationCount == 1)
            #expect(model.selectedSection == .audio)
            #expect(window.title == SettingsSection.audio.title)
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
                onCheckForUpdates: {},
                installStatusItemOnLaunch: false
            )
            defer { coordinator.settingsWindowController.window?.close() }

            try triggerMenuItem(in: coordinator.menuBarController.menu, identifier: MenuBarItemIdentifier.toggleSession)
            let window = try #require(coordinator.settingsWindowController.window)
            #expect(window.isVisible == true)
            #expect(activationCount == 1)
            #expect(model.selectedSection == .apiKey)
            #expect(window.title == SettingsSection.apiKey.title)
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
                onCheckForUpdates: {},
                installStatusItemOnLaunch: false
            )
            defer { coordinator.settingsWindowController.window?.close() }

            try triggerMenuItem(in: coordinator.menuBarController.menu, identifier: MenuBarItemIdentifier.toggleSession)
            let window = try #require(coordinator.settingsWindowController.window)
            #expect(window.isVisible == true)
            #expect(activationCount == 1)
            #expect(model.selectedSection == .general)
            #expect(window.title == SettingsSection.general.title)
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
                onCheckForUpdates: {},
                installStatusItemOnLaunch: false
            )

            let menu = coordinator.menuBarController.menu
            try triggerMenuItem(in: menu, identifier: MenuBarItemIdentifier.toggleSession)
            #expect(model.isSessionRunning == true)
            #expect(engine.snapshotState().sessions.count == 1)
            #expect(coordinator.settingsWindowController.window == nil)
            #expect(activationCount == 0)
            #expect(mic.requestCallCount == 0)

            let stopItem = try #require(findMenuItem(in: menu, identifier: MenuBarItemIdentifier.toggleSession))
            #expect(stopItem.title == "停止翻译会话")

            try triggerMenuItem(in: menu, identifier: MenuBarItemIdentifier.toggleSession)
            #expect(model.isSessionRunning == false)
            #expect(coordinator.settingsWindowController.window == nil)

            let startItem = try #require(findMenuItem(in: menu, identifier: MenuBarItemIdentifier.toggleSession))
            #expect(startItem.title == "启动翻译会话")
        }
    }

    @MainActor
    @Test func microphoneUIDMenuAndPickerFollowSameDeviceAcrossRefresh() async throws {
        _ = NSApplication.shared
        let (model, suite, engine, _, hotkey) = makeIsolatedModel()
        defer { suite.cleanup() }
        let a = FfiAudioDevice(uid: "A-same-tail", name: "USB", isDefault: true, uidReliable: true)
        let b = FfiAudioDevice(uid: "B-same-tail", name: "USB", isDefault: false, uidReliable: true)
        let c = FfiAudioDevice(uid: "C-same-tail", name: "USB", isDefault: false, uidReliable: true)
        engine.showInputs([a, b, c])
        await model.refreshDevices()
        let controller = MenuBarController(model: model, onOpenSettingsSection: { _ in },
                                           onCheckForUpdates: {}, onQuit: {})
        func submenu() throws -> NSMenu {
            try #require(findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.microphoneMenu)?.submenu)
        }
        let menu = try submenu()
        let titles = menu.items.map(\.title)
        #expect(titles[2] != titles[3])
        #expect(titles[2].contains("USB") && !titles[2].contains(b.uid))
        try #require(menu.items[2].isEnabled && menu.items[2].action != nil)
        menu.performActionForItem(at: 2)
        #expect(model.inputDeviceSelection == .fixed(uid: b.uid, name: "USB"))
        let bTag = model.selectedInputDeviceSelection
        model.selectMicrophone(uid: a.uid)
        let aTag = model.selectedInputDeviceSelection
        #expect(aTag != bTag)
        model.selectedInputDeviceSelection = bTag
        model.startSession()
        #expect(engine.snapshotState().configs.last?.inputDeviceUID == b.uid)
        hotkey.simulatePress()
        #expect(model.isPTTPressed)
        model.selectedInputDeviceSelection = aTag
        model.selectedInputDeviceSelection = ""
        model.selectMicrophone(uid: nil)
        #expect(model.selectedInputDeviceSelection == bTag)
        hotkey.simulateRelease()
        engine.showInputs([c, a, b])
        await model.refreshDevices()
        await waitForCondition { (try? submenu().items[3].title) == titles[2] }
        let reordered = try submenu()
        #expect(reordered.items[3].title == titles[2])
        #expect(reordered.items[3].state == .on && reordered.items[1].state == .off)
        let renamed = FfiAudioDevice(uid: b.uid, name: " USB Pro ", isDefault: false, uidReliable: true)
        engine.showInputs([a, renamed])
        await model.refreshDevices()
        #expect(model.selectedInputDeviceName == " USB Pro ")
        #expect(!model.needsSessionRestartForAudioChange)
        #expect(UserDefaultsSettingsStore(userDefaults: suite.defaults).load().inputDeviceSelection
            == .fixed(uid: b.uid, name: " USB Pro "))
        model.selectMicrophone(uid: a.uid)
        #expect(model.needsSessionRestartForAudioChange)
        model.selectedInputDeviceSelection = bTag
        #expect(!model.needsSessionRestartForAudioChange)
        model.stopSession()
        engine.showInputs([a])
        await model.refreshDevices()
        #expect(MenuBarPresentation.make(from: model).microphoneRootTitle == "麦克风： USB Pro （离线）")
        model.startSession()
        #expect(engine.snapshotState().configs.count == 1)
        engine.showInputs([a, b])
        await model.refreshDevices()
        model.startSession()
        #expect(engine.snapshotState().configs.count == 2)
        #expect(engine.snapshotState().configs.last?.inputDeviceUID == b.uid)
        model.selectedInputDeviceSelection = ""
        #expect(model.needsSessionRestartForAudioChange)
        model.restartSessionIfRunning()
        #expect(engine.snapshotState().configs.count == 3)
        #expect(engine.snapshotState().configs.last?.inputDeviceUID == nil)
    }

    @MainActor
    @Test func microphoneUIDUnreliableInputsCannotPinMigrateOrStart() async throws {
        let (model, suite, engine, _, _) = makeIsolatedModel()
        defer { suite.cleanup() }
        let b = FfiAudioDevice(uid: "B", name: "USB", isDefault: true, uidReliable: true)
        let old = try JSONDecoder().decode(FfiAudioDevice.self, from: Data(#"{"uid":"B","name":"USB","is_default":true}"#.utf8))
        let blank = FfiAudioDevice(uid: " ", name: "USB", isDefault: true, uidReliable: true)
        let unreliable = FfiAudioDevice(uid: "B", name: "USB", isDefault: true, uidReliable: false)
        let duplicate = FfiAudioDevice(uid: "B", name: "Other", isDefault: false, uidReliable: true)
        for (inputs, platform) in [([old], FfiPlatform.macOs), ([blank], .macOs), ([unreliable], .macOs),
                                   ([b, duplicate], .macOs), ([b], .other)] {
            engine.showInputs(inputs, platform: platform)
            await model.refreshDevices()
            model.selectMicrophone(uid: inputs[0].uid)
            #expect(model.inputDeviceSelection == .systemDefault)
            let controller = MenuBarController(model: model, onOpenSettingsSection: { _ in },
                                               onCheckForUpdates: {}, onQuit: {})
            let menu = try #require(findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.microphoneMenu)?.submenu)
            #expect(!menu.items[1].isEnabled)
            let rows = MenuBarMicrophoneOption.rows(for: model)
            #expect(Set(rows.map(\.id)).count == rows.count)
            #expect(rows.dropFirst().allSatisfy { !$0.selectable })
            engine.showInputs([b])
            await model.refreshDevices()
            model.selectMicrophone(uid: b.uid)
            engine.showInputs(inputs, platform: platform)
            await model.refreshDevices()
            model.startSession()
            #expect(engine.snapshotState().configs.isEmpty)
            #expect(model.inputDeviceSelection == .fixed(uid: b.uid, name: b.name))
            let presentation = MenuBarPresentation.make(from: model)
            let options = MenuBarMicrophoneOption.rows(for: model)
            #expect(presentation.microphoneOptions == options)
            #expect(Set(options.map(\.id)).count == options.count)
            let checked = options.filter(\.isSelected)
            #expect(checked.count == 1)
            let choice = try #require(checked.first)
            #expect(choice.id == model.selectedInputDeviceSelection)
            #expect(!choice.selectable)
            if inputs[0].uid == blank.uid {
                #expect(choice.title == "USB（离线）")
            } else if inputs.count == 1 {
                #expect(options.count == 2)
                #expect(choice.title == "USB（默认）（不可固定）")
            } else {
                #expect(options.count == 4)
                #expect(choice.title == "USB（不可固定）")
                #expect(options[1].title == "USB（默认）（不可固定）")
                #expect(options[2].title == "Other（不可固定）")
                #expect(!options[1].isSelected && !options[2].isSelected)
            }
            #expect(presentation.microphoneRootTitle == "麦克风：\(choice.title)")
            model.selectMicrophone(uid: nil)
        }
        let composed = FfiAudioDevice(uid: "é", name: "USB", isDefault: true, uidReliable: true)
        let decomposed = FfiAudioDevice(uid: "e\u{301}", name: "USB", isDefault: false, uidReliable: true)
        #expect(composed.uid == decomposed.uid)
        #expect(!composed.uid.utf8.elementsEqual(decomposed.uid.utf8))
        engine.showInputs([composed, decomposed])
        await model.refreshDevices()
        let tags = MenuBarMicrophoneOption.rows(for: model).dropFirst().map(\.id)
        try #require(tags.count == 2)
        #expect(tags[0] != tags[1])
        model.selectMicrophone(uid: composed.uid)
        #expect(model.selectedInputDeviceSelection == tags[0])
        model.startSession()
        let initial = try #require(engine.snapshotState().configs.last?.inputDeviceUID)
        #expect(initial.utf8.elementsEqual(composed.uid.utf8))
        model.selectMicrophone(uid: decomposed.uid)
        #expect(model.selectedInputDeviceSelection == tags[1])
        #expect(model.needsSessionRestartForAudioChange)
        model.restartSessionIfRunning()
        #expect(engine.snapshotState().configs.count == 2)
        #expect(!model.needsSessionRestartForAudioChange)
        let uid = try #require(engine.snapshotState().configs.last?.inputDeviceUID)
        #expect(uid.utf8.elementsEqual(decomposed.uid.utf8))
        engine.showInputs([composed])
        await model.refreshDevices()
        #expect(MenuBarPresentation.make(from: model).microphoneRootTitle == "麦克风：USB（离线）")
        engine.showInputs([decomposed])
        await model.refreshDevices()
        #expect(MenuBarPresentation.make(from: model).microphoneRootTitle == "麦克风：USB")
        #expect(model.selectedInputDeviceSelection == tags[1])
    }

    @MainActor
    @Test func menuBarMicrophoneSubmenuPreservesVerbatimNameOfflineSuffixAndRestartPrompt() async throws {
        _ = NSApplication.shared
        let (model, ephemeral, engine, _, _) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        _ = NSApplication.shared
        let verbatimMicName = "  USB Mic  "
        engine.devicesResult = .success(
            FfiDeviceSnapshot(
                platform: .macOs,
                physicalMics: [
                    FfiAudioDevice(uid: "mic-1", name: "MacBook Pro Microphone", isDefault: true),
                    FfiAudioDevice(uid: "mic-2", name: verbatimMicName, isDefault: false, uidReliable: true),
                ],
                virtualMicReady: true,
                defaultMicLoopback: false,
                outputRoute: .headphones,
                aecCapability: .macOsVoiceProcessingIo
            )
        )

        let controller = MenuBarController(
            model: model,
            onOpenSettingsSection: { _ in },
            onCheckForUpdates: {},
            onQuit: {}
        )

        await model.refreshDevices()
        model.startSession()
        await waitForCondition {
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.microphoneMenu)?.title
                == "麦克风：MacBook Pro Microphone（默认）"
        }

        let micMenuItem = try #require(
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.microphoneMenu)
        )
        let micSubmenu = try #require(micMenuItem.submenu)
        let verbatimIndex = try #require(
            micSubmenu.items.firstIndex { ($0.representedObject as? String) == "mic-2" }
        )
        #expect(micSubmenu.items[verbatimIndex].title == verbatimMicName)
        try #require(micSubmenu.items[verbatimIndex].isEnabled)
        micSubmenu.performActionForItem(at: verbatimIndex)

        #expect(model.selectedInputDeviceName == verbatimMicName)
        #expect(model.needsSessionRestartForAudioChange == true)

        await waitForCondition {
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.restartSession) != nil
        }

        let updatedMicMenuItem = try #require(
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.microphoneMenu)
        )
        #expect(updatedMicMenuItem.title == "麦克风：  USB Mic  ")
        let restartItem = try #require(
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.restartSession)
        )
        #expect(restartItem.image?.isTemplate == true)
        #expect(restartItem.title == "重启会话以生效")

        try triggerMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.restartSession)
        #expect(engine.snapshotState().sessions.count == 2)
        #expect(engine.snapshotState().configs.last?.inputDeviceUID == "mic-2")
        #expect(model.needsSessionRestartForAudioChange == false)
        await waitForCondition {
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.restartSession) == nil
        }

        engine.devicesResult = .success(
            FfiDeviceSnapshot(
                platform: .macOs,
                physicalMics: [
                    FfiAudioDevice(uid: "mic-1", name: "MacBook Pro Microphone", isDefault: true),
                ],
                virtualMicReady: true,
                defaultMicLoopback: false,
                outputRoute: .headphones,
                aecCapability: .macOsVoiceProcessingIo
            )
        )
        let refreshedSubmenu = try #require(
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.microphoneMenu)?.submenu
        )
        try triggerMenuItem(in: refreshedSubmenu, identifier: MenuBarItemIdentifier.refreshDevices)

        await waitForCondition {
            engine.snapshotState().queryCount >= 2
                && findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.microphoneMenu)?.title
                    == "麦克风：  USB Mic  （离线）"
        }

        let offlineMicMenu = try #require(
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.microphoneMenu)
        )
        #expect(offlineMicMenu.title == "麦克风：  USB Mic  （离线）")
        let offlineItem = try #require(
            offlineMicMenu.submenu?.items.first { $0.title == "\(verbatimMicName)（离线）" }
        )
        #expect(offlineItem.state == .on)
        #expect(offlineItem.isEnabled == false)
    }

    @MainActor
    @Test func menuBarLanguageSubmenuHandlesQuickNonQuickMoreLanguagesAndPTTHoldBlock() async throws {
        let (model, ephemeral, engine, _, hotkey) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        var openedSections: [SettingsSection?] = []
        let controller = MenuBarController(
            model: model,
            onOpenSettingsSection: { openedSections.append($0) },
            onCheckForUpdates: {},
            onQuit: {}
        )

        model.setTargetLanguage("th")
        await waitForCondition {
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.languageMenu)?.title
                == "翻译至泰语"
        }

        let languageItem = try #require(
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.languageMenu)
        )
        #expect(languageItem.title == "翻译至泰语")
        let languageSubmenu = try #require(languageItem.submenu)
        let thaiItem = try #require(
            languageSubmenu.items.first { ($0.representedObject as? String) == "th" }
        )
        #expect(thaiItem.state == .on)

        try triggerMenuItem(in: languageSubmenu, identifier: MenuBarItemIdentifier.moreLanguages)
        #expect(openedSections == [.general])

        model.startSession()
        let firstSession = try #require(engine.snapshotState().sessions.first)
        firstSession.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "th"))))
        await Task.yield()

        let jaIndex = try #require(
            languageSubmenu.items.firstIndex { ($0.representedObject as? String) == "ja" }
        )
        languageSubmenu.performActionForItem(at: jaIndex)
        #expect(model.targetLanguage == "ja")
        #expect(engine.snapshotState().sessions.count == 2)

        await waitForCondition {
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.languageMenu)?.title
                == "翻译至日语"
        }

        let secondSession = try #require(engine.snapshotState().sessions.last)
        secondSession.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "ja"))))
        await Task.yield()

        hotkey.simulatePress()
        #expect(model.isPTTPressed == true)

        let updatedLanguageSubmenu = try #require(
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.languageMenu)?.submenu
        )
        let koIndex = try #require(
            updatedLanguageSubmenu.items.firstIndex { ($0.representedObject as? String) == "ko" }
        )
        updatedLanguageSubmenu.performActionForItem(at: koIndex)

        #expect(model.targetLanguage == "ja")
        #expect(engine.snapshotState().sessions.count == 2)
        #expect(model.lastErrorMessage?.contains("按住说话期间") == true)

        await waitForCondition {
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.alertNotice) != nil
        }
        let alertItem = try #require(
            findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.alertNotice)
        )
        #expect(alertItem.image?.isTemplate == true)
        #expect(alertItem.title.hasPrefix("提示："))
        try triggerMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.alertNotice)
        #expect(openedSections == [.general, nil])
    }

    @MainActor
    @Test func menuBarQuitTriggersSafetyTeardownWithLockDuringPTTHold() async throws {
        _ = NSApplication.shared
        let (model, ephemeral, engine, _, hotkey) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        var quitCalls = 0
        let controller = MenuBarController(
            model: model,
            onOpenSettingsSection: { _ in },
            onCheckForUpdates: {},
            onQuit: { quitCalls += 1 }
        )

        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        session.emit(.message(.event(.stateChanged(state: .ready, stateLabel: "已就绪（静音）", targetLang: "en"))))
        await Task.yield()

        hotkey.simulatePress()
        #expect(model.isPTTPressed == true)

        controller.menuWillOpen(controller.menu)
        #expect(controller.isMenuOpen == true)

        try triggerMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.quit)

        #expect(controller.isMenuOpen == false)
        #expect(session.commands().contains(.lock))
        #expect(model.isSessionRunning == false)
        #expect(model.isPTTPressed == false)
        #expect(hotkey.unregisterCount >= 1)
        #expect(quitCalls == 1)
    }

    @MainActor
    @Test func menuBarPresentationPrefersDegradedAlertAndCapsLongNoticeAt42Chars() async throws {
        let (model, ephemeral, engine, _, _) = makeIsolatedModel()
        defer { ephemeral.cleanup() }

        model.startSession()
        let session = try #require(engine.snapshotState().sessions.first)
        session.emit(.message(.event(.error(message: "upstream_error"))))
        session.emit(.message(.event(.connectionStatus(degraded: true, message: "connection_degraded"))))
        await Task.yield()

        let presentation = MenuBarPresentation.make(from: model)
        let alertSummaries = presentation.attentionItems.compactMap { item -> String? in
            if case let .alertNotice(summary) = item { return summary }
            return nil
        }
        #expect(alertSummaries.count == 1)
        let summary = try #require(alertSummaries.first)
        #expect(!summary.contains("\n"))
        #expect(summary.count <= 43)

        let expectedDegraded = SessionFailureMapper.chineseConnectionDegradedMessage(forSafeCode: "connection_degraded")
        #expect(summary == expectedDegraded)

        session.emit(.message(.event(.connectionStatus(degraded: false, message: ""))))
        await Task.yield()

        let fallbackPresentation = MenuBarPresentation.make(from: model)
        let fallbackSummaries = fallbackPresentation.attentionItems.compactMap { item -> String? in
            if case let .alertNotice(summary) = item { return summary }
            return nil
        }
        #expect(fallbackSummaries == [SessionFailureMapper.chineseMessage(forSafeCode: "upstream_error")])
    }
}

extension UILifecycleTests {
    @MainActor @Test func settingsRefreshWarningsAndCancelRecordingAcrossWindowTransitions() {
        let checker = FakeHotkeyConflictChecker()
        let (model, ephemeral, _, _, _) = makeIsolatedModel(checker: checker)
        defer { ephemeral.cleanup() }
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let warning = HotkeyConflict(kind: .systemSymbolicHotKey(actionName: nil), severity: .warning, message: "冲突")
        checker.conflicts[model.hotkeyBinding] = warning
        let window = controller.openSettings(section: .general)
        defer { window.orderOut(nil) }
        #expect(model.hotkeyConflict == warning)
        checker.conflicts.removeAll()
        controller.windowDidBecomeKey(Notification(name: NSWindow.didBecomeKeyNotification, object: window))
        #expect(model.hotkeyConflict == nil)
        checker.conflicts[model.hotkeyBinding] = warning
        controller.windowDidDeminiaturize(Notification(name: NSWindow.didDeminiaturizeNotification, object: window))
        #expect(model.hotkeyConflict == warning)
        model.beginHotkeyRecording()
        #expect(model.isRecordingHotkey)
        controller.windowDidResignKey(Notification(name: NSWindow.didResignKeyNotification, object: window))
        #expect(!model.isRecordingHotkey)
        model.beginHotkeyRecording()
        model.selectedSection = .general
        #expect(model.isRecordingHotkey)
        checker.conflicts.removeAll()
        model.selectedSection = .audio
        #expect(model.selectedSection == .audio && !model.isRecordingHotkey)
        #expect(model.hotkeyRegistered && model.hotkeyConflict == nil)

        model.selectedSection = .general
        let editor = controller.openAPIKeyWindow()
        model.beginHotkeyRecording()
        checker.conflicts[model.hotkeyBinding] = warning
        controller.windowDidBecomeKey(Notification(name: NSWindow.didBecomeKeyNotification, object: editor))
        controller.windowDidDeminiaturize(Notification(name: NSWindow.didDeminiaturizeNotification, object: editor))
        controller.windowDidResignKey(Notification(name: NSWindow.didResignKeyNotification, object: editor))
        #expect(model.isRecordingHotkey && model.hotkeyConflict == nil)
        editor.close()
        #expect(model.isRecordingHotkey && model.hotkeyConflict == nil)
        controller.windowWillClose(Notification(name: NSWindow.willCloseNotification, object: window))
        #expect(!model.isRecordingHotkey)
    }
}

extension UILifecycleTests {
    @MainActor @Test func cancellingRecordingWhileUnboundKeepsErrorBannerHidden() {
        let (model, ephemeral, _, _, _) = makeIsolatedModel(hotkeySucceeds: false)
        defer { ephemeral.cleanup() }
        #expect(!model.hotkeyRegistered && model.lastErrorMessage == nil)
        model.beginHotkeyRecording()
        #expect(model.isRecordingHotkey)
        model.cancelHotkeyRecording()
        #expect(!model.isRecordingHotkey && !model.hotkeyRegistered)
        #expect(model.hotkeyConflict?.kind == .registrationFailed(osStatus: -9878))
        #expect(model.lastErrorMessage == nil)
    }

    @MainActor @Test func fnPermissionHintKeepsRecorderAlignedAtMinimumWidth() throws {
        func recorderTop(authorized: Bool) throws -> CGFloat {
            let permission = FakeModifierMonitoringPermissionProvider()
            permission.authorized = authorized
            let (model, ephemeral, _, _, _) = makeIsolatedModel(fnPermission: permission)
            defer { ephemeral.cleanup() }
            model.refreshFnPermission()
            try #require(model.fnAuthorized == authorized)

            let host = NSHostingView(rootView: SettingsRootView(model: model, openAPIKeyWindow: { _ in }))
            let size = NSSize(width: SonloDesignTokens.settingsMinWidth, height: SonloDesignTokens.settingsMinHeight)
            let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: .borderless,
                                  backing: .buffered, defer: false)
            window.contentView = host
            window.setContentSize(size)
            window.display()
            RunLoop.main.run(until: Date().addingTimeInterval(0.02))
            try #require(host.bounds.size == size)

            func findView(in view: NSView, matching matches: (NSView) -> Bool) -> NSView? {
                if matches(view) { return view }
                for child in view.subviews {
                    if let match = findView(in: child, matching: matches) { return match }
                }
                return nil
            }
            let hintText = "使用 Fn 需授权"
            var visited = Set<ObjectIdentifier>()
            func findHint(in element: any NSAccessibilityProtocol) -> (any NSAccessibilityProtocol)? {
                guard visited.insert(ObjectIdentifier(element)).inserted else { return nil }
                if element.accessibilityValue() as? String == hintText ||
                    element.accessibilityTitle() == hintText ||
                    element.accessibilityLabel() == hintText {
                    return element
                }
                for child in (element as? NSView)?.subviews ?? [] {
                    if let match = findHint(in: child) { return match }
                }
                for case let child as any NSAccessibilityProtocol in element.accessibilityChildren() ?? [] {
                    if let match = findHint(in: child) { return match }
                }
                return nil
            }
            let hint = findHint(in: host)
            if authorized {
                #expect(hint == nil)
            } else {
                let displayed = try #require(hint)
                let singleLine = NSHostingView(rootView: Text(hintText).font(.footnote).fixedSize())
                let height = (displayed as? NSView)?.bounds.height ?? displayed.accessibilityFrame().height
                #expect(height >= singleLine.fittingSize.height && height < singleLine.fittingSize.height * 1.5)
            }
            let recorder = try #require(findView(in: host) {
                type(of: $0) == NSView.self && $0.bounds.size == NSSize(width: 104, height: 28)
            })
            return size.height - recorder.convert(recorder.bounds, to: nil).maxY
        }

        let withHint = try recorderTop(authorized: false)
        let withoutHint = try recorderTop(authorized: true)
        #expect(withHint == withoutHint)
    }

    @MainActor @Test func deniedFnShowsAlertAndOnlyGrantOpensSettings() async throws {
        let permission = FakeModifierMonitoringPermissionProvider()
        let (model, ephemeral, _, _, _) = makeIsolatedModel(fnPermission: permission)
        defer { ephemeral.cleanup() }
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let window = controller.openSettings(section: .general)
        defer {
            if let sheet = window.attachedSheet { window.endSheet(sheet) }
            window.close()
        }
        let f8 = HotkeyBinding(keyCode: 100, carbonModifiers: 0)
        model.setHotkeyBinding(f8)
        model.startSession()
        defer { model.stopSession() }
        window.display()
        #expect(window.attachedSheet == nil)

        func pumpWindow() {
            window.display()
            RunLoop.main.run(until: Date().addingTimeInterval(0.01))
        }

        model.beginHotkeyRecording()
        for _ in 0..<5 { pumpWindow() }
        for flags: NSEvent.ModifierFlags in [.function, []] {
            NSApplication.shared.sendEvent(try makeKeyEvent(
                type: .flagsChanged, characters: "", modifiers: flags, keyCode: 63
            ))
        }

        func button(_ title: String, in view: NSView) -> NSButton? {
            if let button = view as? NSButton, button.title == title { return button }
            for child in view.subviews {
                if let match = button(title, in: child) { return match }
            }
            return nil
        }

        for action in ["取消", "去授权"] {
            if action == "去授权" { model.resetHotkeyToDefault() }
            #expect(!model.isRecordingHotkey && model.hotkeyRegistered && model.hotkeyBinding == f8)
            #expect(model.isSessionRunning && permission.opens == 0)
            for _ in 0..<100 where window.attachedSheet == nil {
                pumpWindow()
            }
            let content = try #require(window.attachedSheet?.contentView)
            let choice = try #require(button(action, in: content))
            choice.performClick(nil)
            for _ in 0..<100 {
                pumpWindow()
                if window.attachedSheet == nil && !model.showFnPermissionAlert { break }
            }
            try #require(window.attachedSheet == nil)
            #expect(permission.opens == (action == "取消" ? 0 : 1))
        }
        permission.authorized = true
        model.refreshFnPermission()
        model.resetHotkeyToDefault()
        window.display()
        #expect(model.hotkeyBinding == .fn && window.attachedSheet == nil)
    }

    @MainActor @Test func settingsRebindsFnAfterReturningFromSystemSettings() {
        let permission = FakeModifierMonitoringPermissionProvider()
        let (model, ephemeral, _, _, hotkey) = makeIsolatedModel(fnPermission: permission)
        defer { ephemeral.cleanup() }
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let window = controller.openSettings(section: .general)
        defer { window.orderOut(nil) }
        let transitions: [@MainActor () -> Void] = [
            { controller.windowDidBecomeKey(Notification(name: NSWindow.didBecomeKeyNotification, object: window)) },
            { controller.windowDidDeminiaturize(Notification(name: NSWindow.didDeminiaturizeNotification, object: window)) },
            { controller.openSettings() },
        ]
        for transition in transitions {
            permission.authorized = false
            model.refreshFnPermission()
            #expect(!model.fnAuthorized)
            #expect(!model.hotkeyRegistered && model.hotkeyConflict == .permissionRequired)
            permission.authorized = true
            transition()
            #expect(model.fnAuthorized && permission.opens == 0)
            #expect(model.hotkeyRegistered && model.hotkeyConflict == nil)
            #expect(hotkey.registeredBindings.last == .fn)
            #expect(model.lastErrorMessage == nil)
        }
    }

    @MainActor @Test func recorderAllowsFieldAndWarningClicksAndForwardsOutsideClick() throws {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 300, height: 120),
                              styleMask: .borderless, backing: .buffered, defer: false)
        final class ClickTarget: NSView {
            var clicked = false
            override func mouseDown(with event: NSEvent) { clicked = true }
            override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
        }
        window.orderFrontRegardless()
        defer { window.orderOut(nil) }
        let root = try #require(window.contentView)
        let outside = ClickTarget(frame: NSRect(x: 200, y: 0, width: 80, height: 40))
        root.addSubview(outside)
        let field = NSView(frame: NSRect(x: 0, y: 0, width: 80, height: 40))
        let actions = NSView(frame: NSRect(x: 100, y: 0, width: 80, height: 40))
        root.addSubview(field)
        root.addSubview(actions)
        let monitor = HotkeyRecorderMonitor()
        monitor.field = field
        monitor.warningActions = actions
        var cancelled = false
        monitor.start(onKeyDown: { _ in }, onModifiers: { _ in }, onCancel: { cancelled = true })
        defer { monitor.stop() }
        for x in [20, 120, 220] {
            let event = try #require(NSEvent.mouseEvent(
                with: .leftMouseDown, location: NSPoint(x: x, y: 20), modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                context: nil, eventNumber: 1, clickCount: 1, pressure: 1
            ))
            NSApplication.shared.sendEvent(event)
            #expect(cancelled == (x == 220))
            #expect(outside.clicked == (x == 220))
        }
    }

    @MainActor @Test func recorderCommitsFnOnlyAfterUninterruptedSoloRelease() throws {
        let monitor = HotkeyRecorderMonitor()
        defer { monitor.stop() }
        var captured: [HotkeyBinding] = []
        var symbols: [String] = []
        func start() {
            monitor.start(onKeyDown: { captured.append($0) }, onModifiers: { symbols = $0 }, onCancel: {})
        }
        func flags(_ modifiers: NSEvent.ModifierFlags, code: UInt16 = 63) throws {
            NSApplication.shared.sendEvent(try makeKeyEvent(type: .flagsChanged, characters: "", modifiers: modifiers, keyCode: code))
        }
        start()
        try flags(.function)
        #expect(symbols == ["Fn"] && captured.isEmpty)
        try flags([])
        #expect(captured == [.fn])
        try flags(.function)
        NSApplication.shared.sendEvent(try makeKeyEvent(characters: "", modifiers: .function, keyCode: 96))
        try flags([])
        try flags(.function)
        try flags([.function, .shift], code: 56)
        #expect(symbols == ["⇧"])
        try flags(.function, code: 56)
        try flags([])
        try flags(.function)
        monitor.stop()
        start()
        try flags([])
        #expect(captured == [.fn, HotkeyBinding(keyCode: 96, carbonModifiers: 0)])
    }

    @MainActor @Test func recorderMonitorCapturesKeysAndBareEscapeOnlyWhileActive() throws {
        let monitor = HotkeyRecorderMonitor()
        defer { monitor.stop() }
        var captured: [HotkeyBinding] = []
        var cancelled = false
        monitor.start(onKeyDown: { captured.append($0) }, onModifiers: { _ in }, onCancel: { cancelled = true })
        let event = try makeKeyEvent(characters: "k", modifiers: [.control, .shift], keyCode: 40)
        NSApplication.shared.sendEvent(event)
        #expect(captured == [HotkeyBinding(keyCode: 40, carbonModifiers: 0x1200)])
        NSApplication.shared.sendEvent(try makeKeyEvent(characters: "\u{1b}", modifiers: .option, keyCode: 53))
        #expect(!cancelled)
        #expect(captured.last == HotkeyBinding(keyCode: 53, carbonModifiers: 0x800))
        NSApplication.shared.sendEvent(try makeKeyEvent(characters: "\u{1b}", modifiers: [], keyCode: 53))
        #expect(cancelled)
        monitor.stop()
        NSApplication.shared.sendEvent(event)
        #expect(captured.count == 2)
    }

    @MainActor
    @Test func translationModelEditorCommitsOnlySuccessfulRequest() {
        let store = InMemoryKeychainStore()
        let (model, ephemeral, _, _, _) = makeIsolatedModel(store: store)
        defer { ephemeral.cleanup() }
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let parent = controller.openSettings(section: .apiKey)
        defer { parent.close() }
        model.setModelEnabled(.liveTranslate, enabled: true)
        #expect(model.enabledModels.isEmpty)
        #expect(model.defaultModel == nil)
        controller.openAPIKeyWindow(for: .livePrompt).close()
        controller.openAPIKeyWindow(for: .liveTranslate)
        controller.uiState.draftAPIKey = "test-value"
        store.setWriteFailure(true)
        controller.saveAPIKeyDraft()
        #expect(model.enabledModels.isEmpty)
        #expect(model.defaultModel == nil)
        store.setWriteFailure(false)
        controller.saveAPIKeyDraft()
        #expect(model.enabledModels == [.liveTranslate])
        #expect(model.defaultModel == .liveTranslate)
        #expect(model.saveAPIKey("replacement"))
        #expect(model.enabledModels == [.liveTranslate])
        model.deleteAPIKey()
        #expect(model.enabledModels.isEmpty)
        #expect(model.defaultModel == nil)
    }

    @MainActor
    private final class ControlFrames {
        var bounds = [String: NSRect]()

        init(_ window: NSWindow) throws {
            let original = try #require(window.contentView as? NSHostingView<SettingsRootView>)
            let content = original.rootView.overlayPreferenceValue(SettingsControlBounds.self) { anchors in
                GeometryReader { geometry in
                    let frames = anchors.mapValues { geometry[$0] }
                    Color.clear.allowsHitTesting(false)
                        .onChange(of: frames, initial: true) { _, value in self.bounds = value }
                }
            }
            let host = NSHostingView(rootView: content)
            host.safeAreaRegions = original.safeAreaRegions
            host.sizingOptions = original.sizingOptions
            window.contentView = host
        }
    }

    @MainActor
    private func controls(_ window: NSWindow, _ measured: ControlFrames? = nil) -> [String: NSRect] {
        var frames = measured?.bounds ?? [:]
        var visited = Set<ObjectIdentifier>()
        func collect(_ element: any NSAccessibilityProtocol) {
            guard visited.insert(ObjectIdentifier(element)).inserted else { return }
            let frame = element.accessibilityFrame()
            if frame.width > 0 {
                for name in [element.accessibilityLabel(), element.accessibilityTitle(),
                             element.accessibilityValue() as? String].compactMap({ $0 }) where !name.isEmpty {
                    if frames[name] == nil { frames[name] = frame }
                }
            }
            for child in (element as? NSView)?.subviews ?? [] { collect(child) }
            for case let child as any NSAccessibilityProtocol in element.accessibilityChildren() ?? [] {
                collect(child)
            }
        }
        if let root = window.contentView { collect(root) }
        return frames
    }

    @MainActor
    private func layout(_ window: NSWindow, until ready: () -> Bool) async {
        let deadline = ContinuousClock.now + .seconds(1)
        repeat {
            await layout(window)
        } while !ready() && ContinuousClock.now < deadline
    }

    @MainActor
    private func layout(_ window: NSWindow) async {
        window.layoutIfNeeded()
        window.displayIfNeeded()
        await withCheckedContinuation { continuation in
            RunLoop.main.perform { continuation.resume() }
        }
        window.display()
    }

    @MainActor
    @Test func sharedVoiceModelLayoutAndKeyReplacement() async throws {
        let (model, suite, _, _, _) = makeIsolatedModel(apiKey: nil)
        defer { suite.cleanup() }
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let window = controller.openSettings(section: .apiKey)
        let measured = try ControlFrames(window)
        defer { window.close() }
        controller.openAPIKeyWindow()
        controller.uiState.draftAPIKey = "fixture"
        controller.saveAPIKeyDraft()
        #expect(model.enabledModels == [.livePrompt])
        model.setModelEnabled(.liveTranslate, enabled: true)
        model.setDefaultModel(.liveTranslate)
        controller.openAPIKeyWindow()
        controller.uiState.draftAPIKey = "replacement"
        controller.saveAPIKeyDraft()
        #expect(model.enabledModels == [.livePrompt, .liveTranslate])
        #expect(model.defaultModel == .liveTranslate)
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            window.appearance = NSAppearance(named: appearance)
            var titleHeight: CGFloat?
            for size in [NSSize(width: 820, height: 600), NSSize(width: 700, height: 460)] {
                window.setContentSize(size)
                await layout(window)
                #expect(window.contentView?.bounds.size == size)
                let frames = controls(window, measured)
                #expect(frames["备用模型"] != nil)
                #expect(frames["Gemini Live 音色"] == nil && frames["Gemini Live Translate 音色"] == nil)
                let live = try #require(frames["启用 Gemini Live"])
                let translate = try #require(frames["启用 Gemini Live Translate"])
                #expect(abs(live.midX - translate.midX) <= 1)
                let title = try #require(frames["Gemini Live Translate"])
                #expect(title.height == (titleHeight ?? title.height))
                titleHeight = title.height
                let key = try #require(frames["Google API 密钥"])
                #expect(abs(key.minX - title.minX) <= 1)
                #expect(frames["管理 Google API 密钥"] != nil)
            }
        }
    }

    @MainActor
    @Test func sharedVoicePersistenceAndNextSession() async throws {
        let (model, ephemeral, engine, _, _) = makeIsolatedModel()
        defer { ephemeral.cleanup(); model.stopSession() }
        let store = UserDefaultsSettingsStore(userDefaults: ephemeral.defaults)
        let first = try #require(GeminiVoice("Novel"))
        model.startSession()
        model.setVoice(first)
        #expect(store.load().geminiVoice == first)
        #expect(engine.snapshotState().configs.map(\.voice) == [nil])
        model.setDefaultModel(.liveTranslate)
        model.setDefaultModel(.livePrompt)
        model.setVoice(nil)
        #expect(engine.snapshotState().configs.map(\.voice) == [nil, first, first])
        model.setDefaultModel(.liveTranslate)
        #expect(engine.snapshotState().configs.map(\.voice) == [nil, first, first, nil])
        model.setVoice(first)
        let offline = AppModel(settingsStore: store, keychainStore: InMemoryKeychainStore(initialKey: nil),
                               microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
                               hotkeyController: FakeHotkeyController(), hotkeyConflictChecker: FakeHotkeyConflictChecker(),
                               engineClient: FakeEngineClient())
        #expect(offline.geminiVoice == first)
        let catalog = GeminiVoiceCatalog { request in
            #expect(request.value(forHTTPHeaderField: "x-goog-api-key") == "test-key")
            return Data(#"{"voices":[{"type":"prebuilt","id":"novel","display_name":"Novel"}]}"#.utf8)
        }
        await #expect(throws: (any Error).self) { try await offline.loadVoices(using: catalog) }
        #expect(try await model.loadVoices(using: catalog).first?.voice == first)
        #expect(model.geminiVoice == first)
    }

    @MainActor
    @Test func sharedVoiceSetupRetryAndReopen() async throws {
        let (model, suite, _, _, _) = makeIsolatedModel(apiKey: nil)
        defer { suite.cleanup() }
        var requests = 0
        let page = VoicePageState(catalog: GeminiVoiceCatalog { _ in
            requests += 1
            if requests == 1 { throw URLError(.notConnectedToInternet) }
            if requests == 2 { return Data("{}".utf8) }
            return Data(#"{"voices":[{"type":"prebuilt","id":"puck","display_name":"Puck"}]}"#.utf8)
        })
        model.voicePage = page
        let section = try #require(SettingsSection.allCases.first { $0.title == "音色选择" })
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let window = controller.openSettings(section: section)
        let measured = try ControlFrames(window)
        defer { window.close() }
        window.setContentSize(NSSize(width: 700, height: 460))
        await layout(window)
        #expect(page.state == .needsSetup && requests == 0)
        #expect(controls(window, measured)["前往模型"] != nil)
        model.selectedSection = .apiKey
        #expect(model.saveAPIKey("fixture"))
        let kore = try #require(GeminiVoice("Kore"))
        model.setVoice(kore)
        model.startSession()
        model.stopSession()
        await layout(window)
        #expect(requests == 0)
        model.selectedSection = section
        await waitForCondition { page.state == .failed }
        #expect(page.state == .failed && requests == 1)
        await layout(window)
        #expect(controls(window, measured)["Kore"] != nil)
        model.setVoice(nil)
        #expect(model.geminiVoice == nil)
        page.retry(model)
        await waitForCondition { page.state == .empty }
        #expect(page.state == .empty && requests == 2)
        page.retry(model)
        let puck = try #require(GeminiVoice("Puck"))
        let loaded = VoicePageState.State.loaded([VoiceEntry(voice: puck, hint: "明快活泼")])
        await waitForCondition { page.state == loaded }
        #expect(page.state == loaded && requests == 3)
        model.setVoice(puck)
        window.close()
        #expect(controller.openSettings() === window)
        await layout(window)
        #expect(window.title == "音色选择" && window.minSize == NSSize(width: 700, height: 460))
        #expect(controls(window, measured)["试听 Puck"] != nil)
        #expect(page.state == loaded && model.geminiVoice == puck && requests == 3)
    }

    @MainActor
    @Test(arguments: [SystemSafetyEvent.screenLocked, .systemSleep, .userSessionResigned, .appWillTerminate])
    func voiceSafetyEventStopsPreviewWithoutSession(_ event: SystemSafetyEvent) async throws {
        let (model, suite, _, _, _) = makeIsolatedModel()
        defer { suite.cleanup() }
        var pending: CheckedContinuation<Data, Never>?
        var requests = 0
        var starts = 0
        var playing = false
        let preview = VoicePreviewController(request: { _ in
            requests += 1
            if requests == 2 {
                return await withCheckedContinuation { pending = $0 }
            }
            return Data()
        }, play: { _, _ in
            starts += 1
            playing = true
            return { playing = false }
        })
        let page = VoicePageState(catalog: GeminiVoiceCatalog { _ in
            Data(#"{"voices":[{"type":"prebuilt","id":"puck","display_name":"Puck"}]}"#.utf8)
        }, preview: preview)
        model.voicePage = page
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let window = controller.openSettings(section: .voice)
        defer { window.close(); pending?.resume(returning: Data()) }
        await waitForCondition { !page.entries.isEmpty }
        let voice = try #require(page.entries.first?.voice)
        try #require(!model.isSessionRunning)
        page.toggle(voice, model: model)
        await waitForCondition { playing }
        try #require(playing)
        model.handleSystemSafetyEvent(event)
        #expect(!playing && preview.active == nil)

        page.stop()
        let delayed = Task { await preview.toggle(voice) }
        await waitForCondition { pending != nil }
        let download = try #require(pending)
        model.handleSystemSafetyEvent(event)
        #expect(preview.active == nil)
        pending = nil
        download.resume(returning: Data())
        await delayed.value
        #expect(starts == 1 && !playing)

        page.stop()
        page.toggle(voice, model: model)
        model.handleSystemSafetyEvent(event)
        await layout(window)
        #expect(requests == 2 && starts == 1 && preview.active == nil)
    }

    @MainActor
    @Test func sharedVoiceStaleLoadsAndPreviewCancellation() async throws {
        let (model, suite, engine, _, _) = makeIsolatedModel()
        defer { suite.cleanup(); model.stopSession() }
        var pending = [CheckedContinuation<Data, Error>]()
        var samples = 0
        var playing = false
        let preview = VoicePreviewController(request: { _ in
            samples += 1
            return Data()
        }, play: { _, _ in
            playing = true
            return { playing = false }
        })
        let page = VoicePageState(catalog: GeminiVoiceCatalog { _ in
            try await withCheckedThrowingContinuation { pending.append($0) }
        }, preview: preview)
        model.voicePage = page
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let window = controller.openSettings(section: .apiKey)
        defer {
            window.close()
            for request in pending { request.resume(throwing: CancellationError()) }
        }
        model.startSession()
        await layout(window)
        #expect(pending.isEmpty && samples == 0)
        let section = try #require(SettingsSection.allCases.first { $0.title == "音色选择" })
        model.selectedSection = section
        await waitForCondition { pending.count == 1 }
        try #require(pending.count == 1)
        model.handleHotkeyPressed()
        model.setDefaultModel(.liveTranslate)
        #expect(model.defaultModel == .livePrompt && page.state == .loading)
        model.handleHotkeyReleased()
        model.setDefaultModel(.liveTranslate)
        await waitForCondition { pending.count == 2 }
        #expect(engine.snapshotState().configs.map(\.pipeline) == [.livePrompt, .liveTranslate])
        #expect(model.selectedSection == section)
        window.close()
        model.setDefaultModel(.livePrompt)
        await layout(window)
        #expect(pending.count == 2)
        controller.openSettings()
        await waitForCondition { pending.count == 3 }
        try #require(pending.count == 3)
        pending.removeLast().resume(returning: Data(#"{"voices":[{"type":"prebuilt","id":"puck","display_name":"Puck"}]}"#.utf8))
        let puck = try #require(GeminiVoice("Puck"))
        let loaded = VoicePageState.State.loaded([VoiceEntry(voice: puck, hint: "明快活泼")])
        await waitForCondition { page.state == loaded }
        pending.removeFirst().resume(returning: Data("{}".utf8))
        pending.removeFirst().resume(throwing: URLError(.cancelled))
        await layout(window)
        #expect(page.state == loaded && samples == 0)
        page.toggle(puck, model: model)
        model.handleHotkeyPressed()
        page.toggle(puck, model: model)
        model.handleHotkeyReleased()
        await layout(window)
        #expect(samples == 0 && !playing)
        for action in 0..<5 {
            page.toggle(puck, model: model)
            await waitForCondition { playing }
            try #require(playing)
            #expect(model.geminiVoice == nil)
            switch action {
            case 0: model.setDefaultModel(.liveTranslate)
            case 1: model.handleHotkeyPressed(); model.handleHotkeyReleased()
            case 2: model.selectedSection = .audio; model.selectedSection = section
            case 3: window.close(); controller.openSettings()
            default: model.setVoice(puck)
            }
            #expect(!playing && preview.active == nil)
            #expect(page.state == loaded && pending.isEmpty)
        }
        #expect(samples == 5 && model.geminiVoice == puck)
    }

    @MainActor
    @Test func backupModelRequiresExplicitConsentAndClearsStaleSelections() {
        let (model, suite, engine, _, _) = makeIsolatedModel()
        defer { suite.cleanup() }
        let store = UserDefaultsSettingsStore(userDefaults: suite.defaults)
        let key = "sonlo.settings.backupModel"
        #expect(model.backupModel == nil)
        model.setBackupModel(.livePrompt)
        #expect(model.backupModel == nil)
        model.setVoice(GeminiVoice("Novel"))
        model.setBackupModel(.liveTranslate)
        #expect(store.load().backupModel == .liveTranslate)
        #expect(store.load().defaultModel == .livePrompt)
        model.startSession()
        defer { model.stopSession() }
        model.setBackupModel(nil)
        model.setModelEnabled(.liveTranslate, enabled: false)
        model.handleHotkeyPressed()
        model.setDefaultModel(.liveTranslate)
        #expect(model.defaultModel == .livePrompt && model.backupModel == .liveTranslate)
        #expect(model.enabledModels.contains(.liveTranslate))
        model.handleHotkeyReleased()
        model.setDefaultModel(.liveTranslate)
        #expect(model.backupModel == nil && store.load().backupModel == nil)
        let configs = engine.snapshotState().configs
        #expect(configs.map(\.pipeline) == [.livePrompt, .liveTranslate])
        #expect(configs.map(\.backupPipeline) == [.liveTranslate, nil])
        #expect(configs.map(\.voice) == [GeminiVoice("Novel"), GeminiVoice("Novel")])
        model.stopSession()
        model.setBackupModel(.livePrompt)
        #expect(model.backupModel == .livePrompt)
        model.setBackupModel(nil)
        #expect(store.load().backupModel == nil)
        model.setBackupModel(.livePrompt)
        model.setModelEnabled(.livePrompt, enabled: false)
        model.setBackupModel(.livePrompt)
        #expect(model.backupModel == nil)
        for raw in ["unknown", "live-translate", "live-prompt"] {
            suite.defaults.set(raw, forKey: key)
            #expect(store.load().backupModel == nil)
            #expect(suite.defaults.object(forKey: key) == nil)
        }
        model.setModelEnabled(.livePrompt, enabled: true)
        #expect(model.backupModel == nil)
        model.setBackupModel(.livePrompt)
        #expect(store.load().backupModel == .livePrompt)
        model.deleteAPIKey()
        #expect(model.backupModel == nil && store.load().backupModel == nil)
    }

    @MainActor
    @Test func translationModelMenuTracksSelectionAndSession() async throws {
        let (model, ephemeral, engine, _, _) = makeIsolatedModel()
        defer { ephemeral.cleanup() }
        var opened: SettingsSection?
        let controller = MenuBarController(model: model, onOpenSettingsSection: { opened = $0 })
        #expect(model.enabledModels == [.livePrompt, .liveTranslate])
        #expect(model.defaultModel == .livePrompt)
        model.startSession()
        defer { model.stopSession() }
        model.handleHotkeyPressed()
        model.setDefaultModel(.liveTranslate)
        #expect(model.defaultModel == .livePrompt)
        model.handleHotkeyReleased()
        let root = try #require(findMenuItem(in: controller.menu, identifier: MenuBarItemIdentifier.modelMenu))
        #expect(root.title == "翻译服务：Gemini Live")
        let menu = try #require(root.submenu)
        #expect(menu.items.last?.identifier == MenuBarItemIdentifier.manageModels)
        #expect(menu.items.map(\.title) == ["Gemini Live", "Gemini Live Translate", "", "管理模型…"])
        #expect(menu.items.first?.state == .on)
        controller.menuWillOpen(controller.menu)
        defer { controller.menuDidClose(controller.menu) }
        menu.performActionForItem(at: 1)
        #expect(model.defaultModel == .liveTranslate)
        model.setDefaultModel(.liveTranslate)
        model.setModelEnabled(.liveTranslate, enabled: false)
        #expect(model.enabledModels.contains(.liveTranslate))
        model.setModelEnabled(.livePrompt, enabled: false)
        model.setDefaultModel(.livePrompt)
        #expect(model.defaultModel == .liveTranslate)
        #expect(engine.snapshotState().configs.map(\.pipeline) == [.livePrompt, .liveTranslate])
        await waitForCondition { menu.items.count == 3 }
        #expect(root.title == "翻译服务：Gemini Live Translate")
        #expect(menu.items.map(\.title) == ["Gemini Live Translate", "", "管理模型…"])
        #expect(menu.items.first?.state == .on)
        model.setModelEnabled(.livePrompt, enabled: true)
        model.setDefaultModel(.livePrompt)
        await waitForCondition { menu.items.first?.title == "Gemini Live" }
        #expect(root.title == "翻译服务：Gemini Live")
        #expect(menu.items.first?.title == "Gemini Live")
        #expect(menu.items.first?.state == .on)
        model.deleteAPIKey()
        await waitForCondition { menu.items.count == 1 }
        #expect(root.title == "翻译服务：未配置")
        #expect(menu.items.map(\.title) == ["管理模型…"])
        menu.performActionForItem(at: 0)
        #expect(opened == .apiKey)
    }

    @MainActor
    @Test func translationModelPersistenceNormalizesInvalidPreferences() {
        let (model, ephemeral, _, _, _) = makeIsolatedModel()
        defer { ephemeral.cleanup() }
        func reload() -> AppModel {
            AppModel(
                settingsStore: UserDefaultsSettingsStore(userDefaults: ephemeral.defaults),
                keychainStore: InMemoryKeychainStore(initialKey: "test-key"),
                microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
                hotkeyController: FakeHotkeyController(),
                hotkeyConflictChecker: FakeHotkeyConflictChecker(),
                engineClient: FakeEngineClient()
            )
        }
        model.setBackupModel(.liveTranslate)
        #expect(reload().backupModel == .liveTranslate)
        model.setDefaultModel(.liveTranslate)
        model.setModelEnabled(.livePrompt, enabled: false)
        model.setHideHUDWhenIdle(true)
        #expect(reload().enabledModels == [.liveTranslate])
        #expect(reload().defaultModel == .liveTranslate)
        ephemeral.defaults.set(["unknown", "live-translate"], forKey: "sonlo.settings.enabledModels")
        ephemeral.defaults.set("live-prompt", forKey: "sonlo.settings.defaultModel")
        #expect(reload().enabledModels == [.liveTranslate])
        #expect(reload().defaultModel == .liveTranslate)
        ephemeral.defaults.set(["unknown"], forKey: "sonlo.settings.enabledModels")
        ephemeral.defaults.set("unknown", forKey: "sonlo.settings.defaultModel")
        #expect(reload().enabledModels == [.livePrompt, .liveTranslate])
        #expect(reload().defaultModel == .livePrompt)
    }

    @MainActor private static var clickNumber = 0

    @MainActor
    func clickControl(in window: NSWindow, frame: NSRect) throws {
        let root = try #require(window.contentView)
        let point = NSPoint(x: frame.midX, y: root.bounds.height - frame.midY)
        try #require(root.bounds.contains(point))
        try clickControl(in: window, point: point)
    }

    @MainActor
    private func clickControl(in window: NSWindow, point: NSPoint) throws {
        Self.clickNumber += 1
        func event(_ type: NSEvent.EventType) throws -> NSEvent {
            try #require(NSEvent.mouseEvent(
                with: type, location: point, modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber, context: nil,
                eventNumber: Self.clickNumber, clickCount: 1, pressure: 1
            ))
        }
        let down = try event(.leftMouseDown)
        let up = try event(.leftMouseUp)
        // Only a nested tracking loop needs the release before mouseDown returns.
        let post: @MainActor @Sendable () -> Void = {
            NSApp.postEvent(up, atStart: true)
        }
        let release = Timer(timeInterval: 0, repeats: false) { _ in
            MainActor.assumeIsolated { post() }
        }
        RunLoop.main.add(release, forMode: .eventTracking)
        window.sendEvent(down)
        if release.isValid {
            release.invalidate()
            window.sendEvent(up)
        }
    }

    @MainActor
    @Test func clickMakesReleaseAvailableDuringMouseDown() async throws {
        final class Receiver: NSView {
            var trackedRelease = false
            var deliveredReleases = 0

            override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

            override func mouseDown(with event: NSEvent) {
                guard !trackedRelease else { return }
                window?.trackEvents(matching: .leftMouseUp, timeout: 0.1, mode: .eventTracking) { up, stop in
                    stop.pointee = true
                    guard let up else { return }
                    trackedRelease = up.windowNumber == event.windowNumber && up.eventNumber == event.eventNumber
                    if !trackedRelease { NSApp.postEvent(up, atStart: true) }
                }
            }

            override func mouseUp(with event: NSEvent) { deliveredReleases += 1 }
        }

        _ = NSApplication.shared
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 80, height: 40),
                              styleMask: .borderless, backing: .buffered, defer: false)
        let root = try #require(window.contentView)
        let receiver = Receiver(frame: root.bounds)
        root.addSubview(receiver)
        window.orderFrontRegardless()
        defer { window.orderOut(nil) }
        await layout(window)

        try clickControl(in: window, frame: receiver.frame)
        #expect(receiver.trackedRelease)
        #expect(receiver.deliveredReleases == 0)
        try clickControl(in: window, frame: receiver.frame)
        #expect(receiver.deliveredReleases == 1)
    }

    @MainActor
    @Test func MeetingPreferenceEntryAtMinimumWidth() async throws {
        let (model, suite, engine, _, _) = makeIsolatedModel()
        defer { suite.cleanup() }
        let koreCatalog = Data(#"{"voices":[{"type":"prebuilt","id":"kore","display_name":"Kore","gender":"female","pitch":"medium"}]}"#.utf8)
        model.voicePage = VoicePageState(catalog: GeminiVoiceCatalog { _ in koreCatalog })
        model.saveMeetingPreference(bundleID: "org.call", language: "ja", voice: GeminiVoice("Kore"))
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let window = controller.openSettings(section: .general)
        defer { window.close() }
        let measured = try ControlFrames(window)
        window.setContentSize(NSSize(width: 700, height: 460))
        await layout(window) { measured.bounds["会议偏好"] != nil }
        let root = try #require(window.contentView)
        func scrollView(in view: NSView) -> NSScrollView? {
            if let scroll = view as? NSScrollView { return scroll }
            for child in view.subviews {
                if let scroll = scrollView(in: child) { return scroll }
            }
            return nil
        }
        func click(_ name: String) async throws {
            var frame = try #require(measured.bounds[name], "Missing control \(name)")
            if !root.bounds.contains(frame), let scroll = scrollView(in: root), let document = scroll.documentView {
                let targetY = max(0, min(document.bounds.height - scroll.documentVisibleRect.height,
                                         scroll.documentVisibleRect.minY + (frame.maxY > root.bounds.maxY ? frame.maxY - root.bounds.maxY + 24 : 120)))
                document.scroll(NSPoint(x: 0, y: targetY))
                await layout(window)
                frame = try #require(measured.bounds[name], "Missing control \(name)")
            }
            #expect(root.bounds.contains(frame) && frame.width > 0)
            try clickControl(in: window, frame: frame)
        }
        try await click("会议偏好")
        await layout(window) { measured.bounds["下次使用 org.call"] != nil }
        #expect(window.minSize == NSSize(width: 700, height: 460))
        try await click("下次使用 org.call")
        await layout(window) { measured.bounds["取消选择 org.call"] != nil }
        #expect(model.pendingMeetingAppID == "org.call")
        // Verify Voice settings shows the one-time override in top card without Meeting Preferences editor and cancels it in-place (F5-E24)
        model.selectedSection = .voice
        await layout(window) { measured.bounds["取消本次偏好"] != nil && model.voicePage.entries.count == 1 }
        #expect(measured.bounds["会议偏好"] == nil)
        #expect(model.effectiveVoiceName == "Kore" && model.effectiveVoiceSourceLabel == "Gemini 预设")
        try await click("取消本次偏好")
        await layout(window) { model.pendingMeetingAppID == nil && measured.bounds["取消本次偏好"] == nil }
        #expect(model.pendingMeetingAppID == nil)
        #expect(model.effectiveVoiceName == "默认音色")
        model.selectedSection = .general
        await layout(window) { measured.bounds["会议偏好"] != nil }
        try await click("会议偏好")
        await layout(window) { measured.bounds["下次使用 org.call"] != nil && measured.bounds["编辑 org.call"] != nil }
        try #require(measured.bounds["下次使用 org.call"] != nil)
        try await click("编辑 org.call")
        await layout(window) { measured.bounds["保存会议偏好"] != nil }
        #expect(measured.bounds["保存会议偏好"] != nil)
        #expect(engine.snapshotState().configs.isEmpty && model.geminiVoice == nil)
    }

    @MainActor
    @Test func sharedVoiceScrollChangesOnlyOnSelection() async throws {
        let (model, suite, engine, _, _) = makeIsolatedModel()
        defer { suite.cleanup() }
        let names = (97...116).map { "Voice" + String(UnicodeScalar($0)!) } + ["Zephyr"]
        let data = try JSONSerialization.data(withJSONObject: ["voices": names.map {
            ["type": "prebuilt", "id": $0.lowercased(), "display_name": $0,
             "gender": $0 == "Zephyr" ? "female" : "male",
             "pitch": $0 == "Zephyr" ? "low" : "medium"]
        }])
        let preview = VoicePreviewController(request: { _ in Data() }, play: { _, _ in {} })
        model.voicePage = VoicePageState(catalog: GeminiVoiceCatalog { _ in data }, preview: preview)
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let window = controller.openSettings(section: .voice)
        defer { window.close() }
        let measured = try ControlFrames(window)
        window.setContentSize(NSSize(width: 700, height: 460))
        await layout(window) { model.voicePage.entries.count == names.count }
        #expect(model.voicePage.selectedTab == .defaultVoice)
        func click(_ name: String) throws {
            let frame = try #require(measured.bounds[name], "Missing control \(name)")
            try clickControl(in: window, frame: frame)
        }
        // Switch to Gemini tab without changing saved global choice or checking X-VC runtime (F5-E22)
        try click("来源：Gemini 预设")
        await layout(window) { measured.bounds["Voicea"] != nil }
        #expect(model.selectedVoiceSource == .defaultVoice)
        #expect(await engine.voices.checks == 0)
        func scrollView(in view: NSView) -> NSScrollView? {
            if let scroll = view as? NSScrollView { return scroll }
            for child in view.subviews {
                if let scroll = scrollView(in: child) { return scroll }
            }
            return nil
        }
        let root = try #require(window.contentView)
        let scroll = try #require(scrollView(in: root))
        let document = try #require(scroll.documentView)
        let top = scroll.documentVisibleRect.minY
        document.scroll(NSPoint(x: 0, y: document.bounds.height - scroll.documentVisibleRect.height))
        await layout(window)
        let bottom = scroll.documentVisibleRect.minY
        try #require(bottom > top)
        try click("试听 Zephyr")
        await layout(window) { measured.bounds["停止试听 Zephyr"] != nil }
        #expect(preview.active?.name == "Zephyr")
        #expect(model.geminiVoice == nil && scroll.documentVisibleRect.minY == bottom)
        // Selecting Zephyr checks it in place without scrolling to top or reordering (F5-E23)
        let zephyrBefore = try #require(measured.bounds["Zephyr"])
        try click("Zephyr")
        await layout(window) { model.geminiVoice?.name == "Zephyr" && preview.active == nil }
        #expect(preview.active == nil && model.geminiVoice?.name == "Zephyr")
        #expect(abs(scroll.documentVisibleRect.minY - bottom) <= 1, "top \(top), current \(scroll.documentVisibleRect.minY), bottom \(bottom)")
        let zephyrAfter = try #require(measured.bounds["Zephyr"])
        #expect(abs(zephyrAfter.midY - zephyrBefore.midY) <= 2)
        // Scroll back to top and switch to Personal tab without mutating selection or checking runtime (F5-E22)
        document.scroll(NSPoint(x: 0, y: top))
        await layout(window) { measured.bounds["来源：我的音色"].map(root.bounds.contains) == true }
        try click("来源：我的音色")
        await layout(window) { measured.bounds["录制我的音色"] != nil }
        #expect(model.selectedVoiceSource == .gemini(try #require(GeminiVoice("Zephyr"))))
        #expect(model.effectiveVoiceName == "Zephyr" && model.effectiveVoiceSourceLabel == "Gemini 预设")
        #expect(await engine.voices.checks == 0)
        try click("来源：Gemini 预设")
        await layout(window) { measured.bounds["搜索 Gemini 预设"] != nil }
        // Instant search, select filtered preset, no-match clear, and verify in-place selection (F5-E23)
        model.voicePage.searchQuery = "voiceb"
        await layout(window) { measured.bounds["Voiceb"] != nil && measured.bounds["Voicea"] == nil }
        try click("Voiceb")
        await layout(window) { model.geminiVoice?.name == "Voiceb" }
        #expect(model.effectiveVoiceName == "Voiceb")
        model.voicePage.searchQuery = "no-match-xyz"
        await layout(window) { measured.bounds["清空搜索"] != nil }
        #expect(measured.bounds["Voiceb"] == nil)
        try click("清空搜索")
        await layout(window) { model.voicePage.searchQuery.isEmpty && measured.bounds["Voicea"] != nil && measured.bounds["Voiceb"] != nil }
        #expect(model.voicePage.searchQuery.isEmpty)
        let voiceA = try #require(measured.bounds["Voicea"])
        let voiceB = try #require(measured.bounds["Voiceb"])
        #expect(voiceA.midY < voiceB.midY)
        // Selecting default voice from Default tab
        try click("来源：默认音色")
        await layout(window) { measured.bounds["默认音色"] != nil }
        try click("默认音色")
        await layout(window) { model.selectedVoiceSource == .defaultVoice }
        #expect(model.geminiVoice == nil)
    }
}
