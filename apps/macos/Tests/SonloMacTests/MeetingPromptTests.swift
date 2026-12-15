import AppKit
import Testing
@testable import SonloMacCore

@MainActor
@Suite(.serialized)
struct MeetingPromptTests {
    private let defaults = EphemeralUserDefaults()
    private let engine = FakeEngineClient()
    private let microphone = FakeMicrophonePermissionProvider()
    private let fn = FakeModifierMonitoringPermissionProvider()
    private let keys = FakeHotkeyController()
    private let lifecycle = FakeLifecycleMonitor()

    private let timer = FakeLingerTimerScheduler()
    private let activity = Activity()

    private final class Activity {
        var time = ContinuousClock.now
        var snapshot: MeetingSnapshot? = [11: MeetingActivity(input: true, output: true)]
        var reads = 0
    }

    private func makeMonitor() -> MeetingCandidateMonitor {
        MeetingCandidateMonitor(activity: { [activity] in
            activity.reads += 1
            return activity.snapshot
        }, now: { [activity] in activity.time }, scheduler: timer)
    }

    private func advance(_ ticks: Int) {
        for _ in 0..<ticks {
            activity.time += .seconds(2)
            timer.fire()
        }
    }

    private func makeApp(key: String? = "fixture") -> AppCoordinator {
        _ = NSApplication.shared
        fn.authorized = true
        keys.fnPermission = fn
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: defaults.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: key),
            microphonePermissionProvider: microphone, hotkeyController: keys,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(), modifierPermissionProvider: fn,
            engineClient: engine
        )
        let app = AppCoordinator(model: model, lifecycleMonitor: lifecycle,
                                 activateApplication: {}, installStatusItemOnLaunch: false)
        app.meetingMonitor = makeMonitor()
        return app
    }

    private func button(_ panel: NSPanel?, _ title: String = "开启翻译") throws -> NSButton {
        let window = try #require(panel)
        try #require(window.isVisible)
        func descendants(_ view: NSView) -> [NSView] {
            [view] + view.subviews.flatMap { descendants($0) }
        }
        let views = descendants(try #require(window.contentView))
        #expect(views.compactMap { $0 as? NSTextField }.contains { $0.stringValue.contains("按住") })
        let action = try #require(views.compactMap { $0 as? NSButton }.first { $0.title == title })
        #expect(!action.isHiddenOrHasHiddenAncestor && !action.visibleRect.isEmpty)
        return action
    }

    @Test func cancelledSampleCannotReadAfterRestart() throws {
        let monitor = makeMonitor()
        var events: [MeetingCandidateState] = []
        monitor.start { events.append($0) }
        let stale = try #require(timer.pendingAction)
        monitor.stop()
        monitor.start { events.append($0) }
        defer { monitor.stop() }
        activity.snapshot = nil
        stale()
        #expect(activity.reads == 2 && events == [.inactive, .inactive])
        advance(1)
        #expect(events == [.inactive, .inactive, .unknown])
    }

    @Test func observationFollowsOptInAndRejectsStaleSamples() throws {
        defer { defaults.cleanup() }
        let app = makeApp()
        let oldMenu = NSApp.mainMenu
        let oldWindows = NSApp.windowsMenu
        defer { NSApp.mainMenu = oldMenu; NSApp.windowsMenu = oldWindows }
        app.applicationDidFinishLaunching(Notification(name: NSApplication.didFinishLaunchingNotification))
        defer { app.applicationWillTerminate(Notification(name: NSApplication.willTerminateNotification)) }
        advance(6)
        #expect(activity.reads == 0 && !timer.hasPendingTimer)
        app.model.meetingPromptEnabled = true
        advance(4)
        #expect(app.meetingPanel == nil)
        advance(1)
        let original = try #require(app.meetingPanel)
        let start = try button(original)
        app.model.meetingPromptEnabled = true
        advance(6)
        #expect(app.meetingPanel === original)
        activity.snapshot = nil
        advance(1)
        #expect(!original.isVisible && app.meetingPanel == nil)
        activity.snapshot = [11: MeetingActivity(input: true, output: true)]
        advance(5)
        #expect(app.meetingPanel == nil)
        advance(1)
        let recovered = try #require(app.meetingPanel)
        start.performClick(nil)
        #expect(app.meetingPanel === recovered)
        activity.snapshot = [:]
        advance(1)
        #expect(!recovered.isVisible && app.meetingPanel == nil)
        activity.snapshot = [11: MeetingActivity(input: true, output: true)]
        advance(6)
        let stale = try #require(timer.pendingAction)
        let oldStart = try button(app.meetingPanel)
        app.model.meetingPromptEnabled = false
        let reads = activity.reads
        stale()
        #expect(activity.reads == reads && !timer.hasPendingTimer && app.meetingPanel == nil)
        app.model.meetingPromptEnabled = true
        stale()
        #expect(activity.reads == reads + 1)
        advance(4)
        #expect(app.meetingPanel == nil)
        advance(1)
        let replacement = try #require(app.meetingPanel)
        oldStart.performClick(nil)
        #expect(app.meetingPanel === replacement)
        lifecycle.emit(.appWillTerminate)
        #expect(app.meetingPanel == nil && !timer.hasPendingTimer)
        #expect(engine.sessions.isEmpty && microphone.requestCallCount == 0)
    }

    @Test func savedOptInStartsAtLaunchAndStopsAtTermination() throws {
        defer { defaults.cleanup() }
        makeApp().model.meetingPromptEnabled = true
        let app = makeApp()
        let oldMenu = NSApp.mainMenu
        let oldWindows = NSApp.windowsMenu
        defer { NSApp.mainMenu = oldMenu; NSApp.windowsMenu = oldWindows }
        app.applicationDidFinishLaunching(Notification(name: NSApplication.didFinishLaunchingNotification))
        advance(5)
        #expect(app.meetingPanel != nil && timer.hasPendingTimer)
        app.applicationWillTerminate(Notification(name: NSApplication.willTerminateNotification))
        let reads = activity.reads
        app.model.meetingPromptEnabled = false
        app.model.meetingPromptEnabled = true
        advance(6)
        #expect(activity.reads == reads && !timer.hasPendingTimer && app.meetingPanel == nil)
        #expect(engine.sessions.isEmpty && microphone.requestCallCount == 0)
    }

    @Test func optInPersistsAndIgnoredEntriesStayDismissed() throws {
        defer { defaults.cleanup() }
        let first = makeApp()
        #expect(!first.model.meetingPromptEnabled)
        first.model.handleMeetingEvent(.entered(0))
        #expect(first.meetingPanel == nil)
        first.model.meetingPromptEnabled = true
        first.model.handleMeetingEvent(.entered(0))
        #expect(first.meetingPanel == nil)
        let app = makeApp()
        #expect(app.model.meetingPromptEnabled)
        app.model.handleMeetingEvent(.entered(0))
        let panel = try #require(app.meetingPanel)
        #expect(panel.styleMask.contains(.nonactivatingPanel))
        #expect(!panel.isKeyWindow)
        app.model.handleMeetingEvent(.entered(0))
        #expect(app.meetingPanel === panel)
        try button(panel, "忽略").performClick(nil)
        app.model.handleMeetingEvent(.entered(0))
        #expect(!panel.isVisible && app.meetingPanel == nil)
        app.model.handleMeetingEvent(.left(0))
        app.model.handleMeetingEvent(.entered(1))
        try button(app.meetingPanel, "忽略").performClick(nil)
        #expect(engine.sessions.isEmpty && microphone.requestCallCount == 0)
        #expect(app.settingsWindowController.window == nil)
        app.model.meetingPromptEnabled = false
        #expect(!makeApp().model.meetingPromptEnabled)
    }

    @Test func staleActionsAndEventsCannotAffectReplacement() throws {
        defer { defaults.cleanup() }
        let app = makeApp()
        let model = app.model
        model.meetingPromptEnabled = true
        model.handleMeetingEvent(.entered(3))
        let a = try #require(app.meetingPanel)
        let start = try button(a)
        let ignore = try button(a, "忽略")
        model.handleMeetingEvent(.entered(5))
        let b = try #require(app.meetingPanel)
        #expect(!a.isVisible)
        model.handleMeetingEvent(.left(3))
        model.handleMeetingEvent(.entered(4))
        start.performClick(nil)
        ignore.performClick(nil)
        #expect(app.meetingPanel === b)
        let second = try button(b)
        model.handleMeetingEvent(.left(5))
        second.performClick(nil)
        model.handleMeetingEvent(.entered(5))
        #expect(!b.isVisible && app.meetingPanel == nil)
        model.handleMeetingEvent(.entered(6))
        let third = try button(app.meetingPanel)
        model.meetingPromptEnabled = false
        model.meetingPromptEnabled = true
        third.performClick(nil)
        model.handleMeetingEvent(.entered(6))
        #expect(app.meetingPanel == nil && engine.sessions.isEmpty)
    }

    @Test func overlappingSafetyEventsRequireAllRecoveries() throws {
        defer { defaults.cleanup() }
        let app = makeApp()
        let oldMenu = NSApp.mainMenu
        let oldWindows = NSApp.windowsMenu
        defer { NSApp.mainMenu = oldMenu; NSApp.windowsMenu = oldWindows }
        app.applicationDidFinishLaunching(Notification(name: NSApplication.didFinishLaunchingNotification, object: NSApp))
        let model = app.model
        model.meetingPromptEnabled = true
        var id: UInt64 = 1
        for (block, resume) in [(SystemSafetyEvent.screenLocked, SystemSafetyEvent.screenUnlocked),
                                (.systemSleep, .systemWake), (.userSessionResigned, .userSessionActive)] {
            model.handleMeetingEvent(.entered(id))
            let old = try button(app.meetingPanel)
            lifecycle.emit(block)
            #expect(app.meetingPanel == nil)
            old.performClick(nil)
            id += 1
            model.handleMeetingEvent(.entered(id))
            #expect(app.meetingPanel == nil)
            lifecycle.emit(resume)
            model.handleMeetingEvent(.entered(id))
            #expect(app.meetingPanel == nil)
            id += 1
        }
        lifecycle.emit(.screenLocked)
        lifecycle.emit(.systemSleep)
        lifecycle.emit(.userSessionResigned)
        lifecycle.emit(.systemWake)
        lifecycle.emit(.screenUnlocked)
        model.handleMeetingEvent(.entered(id))
        #expect(app.meetingPanel == nil && engine.sessions.isEmpty)
        lifecycle.emit(.userSessionActive)
        model.handleMeetingEvent(.entered(id + 1))
        try button(app.meetingPanel).performClick(nil)
        let session = try #require(engine.sessions.first)
        lifecycle.emit(.systemWake)
        #expect(session.commands().isEmpty && model.isSessionRunning)
        lifecycle.emit(.screenLocked)
        #expect(session.commands() == [.lock])
        lifecycle.emit(.screenUnlocked)
        model.handleMeetingEvent(.entered(id + 2))
        let stale = try button(app.meetingPanel)
        lifecycle.emit(.appWillTerminate)
        lifecycle.emit(.userSessionActive)
        stale.performClick(nil)
        model.handleMeetingEvent(.entered(id + 3))
        #expect(app.meetingPanel == nil && engine.sessions.count == 1)
    }

    @Test func confirmOnceRequiresFreshPress() throws {
        defer { defaults.cleanup() }
        let app = makeApp()
        app.model.meetingPromptEnabled = true
        keys.simulatePress()
        app.model.handleMeetingEvent(.entered(1))
        let start = try button(app.meetingPanel)
        #expect(engine.sessions.isEmpty)
        start.performClick(nil)
        start.performClick(nil)
        keys.simulatePress()
        let session = try #require(engine.sessions.first)
        #expect(engine.sessions.count == 1 && session.commands().isEmpty)
        #expect(!app.model.isPTTPressed && app.meetingPanel == nil)
        keys.simulateRelease()
        keys.simulatePress()
        #expect(session.commands() == [.down])
        keys.simulateRelease()
        #expect(session.commands() == [.down, .up])
        app.model.stopSession()
    }

    @Test(arguments: [false, true], [false, true])
    func firstPressAfterRebindingWorksOnce(viaRecorder: Bool, afterConfirmation: Bool) throws {
        defer { defaults.cleanup() }
        let app = makeApp()
        let model = app.model
        defer { model.stopSession() }
        model.meetingPromptEnabled = true
        keys.simulatePress()
        model.handleMeetingEvent(.entered(1))
        let start = try button(app.meetingPanel)
        if afterConfirmation { start.performClick(nil) }

        let replacement = HotkeyBinding(keyCode: 96, carbonModifiers: 0)
        try #require(model.hotkeyBinding != replacement)
        if viaRecorder {
            model.beginHotkeyRecording()
            model.handleRecordedKeyCandidate(replacement)
        } else {
            model.setHotkeyBinding(replacement)
        }
        try #require(keys.registeredBindings.last == replacement)
        if !afterConfirmation { start.performClick(nil) }

        let session = try #require(engine.sessions.first)
        #expect(engine.sessions.count == 1 && session.commands().isEmpty)
        keys.simulatePress()
        #expect(session.commands() == [.down])
        keys.simulatePress()
        #expect(session.commands() == [.down])
        keys.simulateRelease()
        #expect(session.commands() == [.down, .up])
    }

    @Test(arguments: [false, true], [false, true])
    func sameKeyAfterRecordingAcceptsFirstPress(cancel: Bool, afterConfirmation: Bool) throws {
        defer { defaults.cleanup() }
        let app = makeApp()
        let model = app.model
        defer { model.stopSession() }
        model.meetingPromptEnabled = true
        let binding = model.hotkeyBinding
        let stalePress = try #require(keys.onPressed)
        let staleRelease = try #require(keys.onReleased)
        keys.simulatePress()
        model.handleMeetingEvent(.entered(1))
        let start = try button(app.meetingPanel)
        if afterConfirmation { start.performClick(nil) }
        model.beginHotkeyRecording()
        if cancel {
            model.cancelHotkeyRecording()
        } else {
            model.handleRecordedKeyCandidate(binding)
        }
        try #require(!model.isRecordingHotkey && model.hotkeyBinding == binding)
        if !afterConfirmation { start.performClick(nil) }
        let session = try #require(engine.sessions.first)
        stalePress()
        #expect(session.commands().isEmpty)
        keys.simulatePress()
        staleRelease()
        #expect(session.commands() == [.down])
        keys.simulateRelease()
        #expect(session.commands() == [.down, .up])
    }

    @Test func revokedHeldFnRequiresManualStartAndAcceptsFirstPress() throws {
        defer { defaults.cleanup() }
        let app = makeApp()
        let model = app.model
        defer {
            model.stopSession()
            app.settingsWindowController.window?.close()
        }
        model.meetingPromptEnabled = true
        keys.simulatePress()
        model.handleMeetingEvent(.entered(1))
        fn.authorized = false
        try button(app.meetingPanel).performClick(nil)
        #expect(!model.hotkeyRegistered && model.selectedSection == .general)
        #expect(app.settingsWindowController.window?.isVisible == true)
        fn.authorized = true
        model.refreshFnPermission()
        #expect(model.hotkeyRegistered && engine.sessions.isEmpty)
        app.menuBarController.handlePrimaryStartOrStopAction()
        let session = try #require(engine.sessions.first)
        #expect(session.commands().isEmpty)
        keys.simulatePress()
        #expect(session.commands() == [.down])
        keys.simulateRelease()
    }

    @Test(arguments: [SystemSafetyEvent.screenLocked, .systemSleep, .userSessionResigned])
    func missedReleaseDuringInterruptionAcceptsFirstPress(block: SystemSafetyEvent) throws {
        defer { defaults.cleanup() }
        let app = makeApp()
        let model = app.model
        defer { model.stopSession() }
        model.meetingPromptEnabled = true
        let stalePress = try #require(keys.onPressed)
        keys.simulatePress()
        model.handleSystemSafetyEvent(.systemWake)
        model.handleSystemSafetyEvent(block)
        if block != .screenLocked {
            model.handleSystemSafetyEvent(.screenLocked)
            model.handleSystemSafetyEvent(.screenUnlocked)
        }
        #expect(keys.registeredBindings == [.fn])
        let resume: SystemSafetyEvent = block == .screenLocked ? .screenUnlocked :
            (block == .systemSleep ? .systemWake : .userSessionActive)
        model.handleSystemSafetyEvent(resume)
        #expect(keys.registeredBindings == [.fn, .fn])
        #expect(engine.sessions.isEmpty)
        model.handleMeetingEvent(.entered(1))
        try button(app.meetingPanel).performClick(nil)
        let session = try #require(engine.sessions.first)
        stalePress()
        #expect(session.commands().isEmpty)
        keys.simulatePress()
        #expect(session.commands() == [.down])
        model.handleSystemSafetyEvent(.screenLocked)
        #expect(session.commands() == [.down, .lock])
        model.handleSystemSafetyEvent(.appWillTerminate)
        model.handleSystemSafetyEvent(.screenUnlocked)
        #expect(!model.hotkeyRegistered && keys.registeredBindings == [.fn, .fn])
    }

    @Test(arguments: [false, true])
    func confirmationDuringRecordingOpensGeneralAndRequiresManualStart(mouseClick: Bool) throws {
        defer { defaults.cleanup() }
        let app = makeApp()
        let model = app.model
        defer {
            model.stopSession()
            app.settingsWindowController.window?.close()
        }
        model.meetingPromptEnabled = true
        model.beginHotkeyRecording()
        model.handleMeetingEvent(.entered(1))
        let panel = try #require(app.meetingPanel)
        let start = try button(app.meetingPanel)
        let monitor = HotkeyRecorderMonitor()
        defer { monitor.stop() }
        if mouseClick {
            monitor.start(onKeyDown: model.handleRecordedKeyCandidate,
                          onModifiers: model.updateRecordingModifierSymbols, onCancel: model.cancelHotkeyRecording)
            panel.orderFrontRegardless()
            try #require(panel.isVisible)
            panel.contentView?.layoutSubtreeIfNeeded()
            panel.displayIfNeeded()
            let point = start.convert(NSPoint(x: start.bounds.midX, y: start.bounds.midY), to: nil)
            let root = try #require(panel.contentView)
            let hitPoint = root.superview?.convert(point, from: nil) ?? point
            try #require(root.hitTest(hitPoint) === start)
            let timestamp = ProcessInfo.processInfo.systemUptime
            func mouse(_ type: NSEvent.EventType) -> NSEvent? {
                NSEvent.mouseEvent(
                    with: type, location: point, modifierFlags: [],
                    timestamp: type == .leftMouseDown ? timestamp : timestamp + 0.05,
                    windowNumber: panel.windowNumber, context: nil, eventNumber: 42, clickCount: 1,
                    pressure: type == .leftMouseDown ? 1 : 0
                )
            }
            let down = try #require(mouse(.leftMouseDown))
            let up = try #require(mouse(.leftMouseUp))
            final class MouseDownReceiver: NSView {
                var receivedDown = false
                override func mouseDown(with event: NSEvent) { receivedDown = true }
                override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
            }
            let receiver = MouseDownReceiver(frame: start.convert(start.bounds, to: root))
            root.addSubview(receiver)
            defer { receiver.removeFromSuperview() }
            try #require(root.hitTest(hitPoint) === receiver)
            NSApplication.shared.sendEvent(down)
            #expect(receiver.receivedDown)
            #expect(model.isRecordingHotkey)
            #expect(panel.isVisible && engine.sessions.isEmpty)
            NSApplication.shared.sendEvent(up)
        }
        start.performClick(nil)
        #expect(model.isRecordingHotkey)
        #expect(!panel.isVisible)
        #expect(app.meetingPanel == nil && engine.sessions.isEmpty)
        #expect(app.settingsWindowController.window?.isVisible == true)
        #expect(model.selectedSection == .general)
        let replacement = HotkeyBinding(keyCode: 96, carbonModifiers: 0)
        model.handleRecordedKeyCandidate(replacement)
        try #require(model.hotkeyBinding == replacement && !model.isRecordingHotkey)
        start.performClick(nil)
        model.handleMeetingEvent(.entered(1))
        #expect(app.meetingPanel == nil && engine.sessions.isEmpty)
        app.menuBarController.handlePrimaryStartOrStopAction()
        #expect(model.isSessionRunning && engine.sessions.count == 1)
    }

    @Test func heldShortcutAcrossManualStopStillRequiresRelease() throws {
        defer { defaults.cleanup() }
        let app = makeApp()
        app.model.meetingPromptEnabled = true
        app.model.startSession()
        keys.simulatePress()
        app.model.stopSession()
        app.model.handleMeetingEvent(.entered(1))
        try button(app.meetingPanel).performClick(nil)
        try #require(engine.sessions.count == 2)
        let session = engine.sessions[1]
        keys.simulatePress()
        #expect(session.commands().isEmpty)
        keys.simulateRelease()
        keys.simulatePress()
        #expect(session.commands() == [.down])
        keys.simulateRelease()
        app.model.stopSession()
    }

    @Test func manualStartAndHeldSessionIgnoreMeetingChanges() throws {
        defer { defaults.cleanup() }
        let app = makeApp()
        let model = app.model
        model.meetingPromptEnabled = true
        model.handleMeetingEvent(.entered(1))
        let start = try button(app.meetingPanel)
        app.menuBarController.handlePrimaryStartOrStopAction()
        #expect(app.meetingPanel == nil)
        keys.simulatePress()
        model.handleMeetingEvent(.entered(2))
        model.handleMeetingEvent(.left(2))
        start.performClick(nil)
        #expect(app.meetingPanel == nil && model.isPTTPressed)
        #expect(engine.sessions.first?.commands() == [.down])
        keys.simulateRelease()
        model.stopSession()
        start.performClick(nil)
        model.handleMeetingEvent(.entered(2))
        #expect(app.meetingPanel == nil && engine.sessions.count == 1 && !model.isSessionRunning)
    }

    @Test(arguments: [SettingsSection.audio, .apiKey, .general])
    func onlyCurrentConfirmationOpensMissingSetup(section: SettingsSection) throws {
        defer { defaults.cleanup() }
        let app = makeApp(key: section == .apiKey ? nil : "fixture")
        defer { app.settingsWindowController.window?.close() }
        let model = app.model
        model.meetingPromptEnabled = true
        model.handleMeetingEvent(.entered(1))
        let old = try button(app.meetingPanel)
        model.handleMeetingEvent(.entered(2))
        if section == .audio { microphone.state = .notDetermined }
        if section == .general { fn.authorized = false }
        old.performClick(nil)
        #expect(app.settingsWindowController.window == nil)
        let current = try button(app.meetingPanel)
        current.performClick(nil)
        #expect(app.settingsWindowController.window?.isVisible == true)
        #expect(model.selectedSection == section && app.meetingPanel == nil)
        microphone.state = .authorized
        fn.authorized = true
        model.refreshPermissionStatus()
        model.refreshFnPermission()
        current.performClick(nil)
        model.handleMeetingEvent(.entered(2))
        #expect(engine.sessions.isEmpty && app.meetingPanel == nil)
        #expect(microphone.requestCallCount == 0 && microphone.openSettingsCallCount == 0 && fn.opens == 0)
    }

    @Test func engineFailureConsumesConfirmationAndAllowsNewEntry() throws {
        defer { defaults.cleanup() }
        let app = makeApp()
        engine.startError = EngineTransportError.executableNotFound("fixture")
        app.model.meetingPromptEnabled = true
        app.model.handleMeetingEvent(.entered(1))
        let start = try button(app.meetingPanel)
        start.performClick(nil)
        #expect(app.model.lastErrorMessage == SessionFailureMapper.chineseMessage(forSafeCode: "engine_not_found"))
        engine.startError = nil
        start.performClick(nil)
        app.model.handleMeetingEvent(.entered(1))
        #expect(engine.sessions.isEmpty && app.meetingPanel == nil && app.settingsWindowController.window == nil)
        app.model.handleMeetingEvent(.entered(2))
        try button(app.meetingPanel).performClick(nil)
        #expect(engine.sessions.count == 1)
        app.model.stopSession()
    }
}
