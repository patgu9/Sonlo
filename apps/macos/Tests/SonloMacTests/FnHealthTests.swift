import AppKit
import Carbon.HIToolbox
import Testing
@testable import SonloMacCore

@MainActor
final class FakeFnMonitors: FnMonitorProviding {
    var globalAvailable = true
    var localAvailable = true
    var held = false
    var duringInstall: (() -> Void)?
    private(set) var global: FnFlagsHandler?
    private(set) var local: FnFlagsHandler?
    private(set) var live: Set<UUID> = []

    func addGlobal(_ handler: @escaping FnFlagsHandler) -> UUID? {
        global = handler
        return install(globalAvailable)
    }

    func addLocal(_ handler: @escaping FnFlagsHandler) -> UUID? {
        local = handler
        duringInstall?()
        return install(localAvailable)
    }

    private func install(_ available: Bool) -> UUID? {
        guard available else { return nil }
        let id = UUID()
        live.insert(id)
        return id
    }

    func remove(_ id: UUID) { live.remove(id) }
    func isFnDown() -> Bool { held }
}

@MainActor
private final class OfflineHotkeys: HotkeyControlling {
    let fn: CarbonHotkeyController
    let other = FakeHotkeyController()

    init(_ permission: FakeModifierMonitoringPermissionProvider, _ monitors: FakeFnMonitors) {
        fn = CarbonHotkeyController(modifierPermissionProvider: permission, monitors: monitors)
    }

    func register(
        binding: HotkeyBinding,
        onPressed: @escaping @MainActor () -> Void,
        onReleased: @escaping @MainActor () -> Void
    ) -> HotkeyRegistrationResult {
        unregister()
        let controller: any HotkeyControlling = binding.isFnKey ? fn : other
        return controller.register(binding: binding, onPressed: onPressed, onReleased: onReleased)
    }

    func unregister() {
        fn.unregister()
        other.unregister()
    }
}

@MainActor
private final class FnFixture {
    let permission = FakeModifierMonitoringPermissionProvider()
    let monitors = FakeFnMonitors()
    let timer = FakeLingerTimerScheduler()
    let engine = FakeEngineClient()
    let defaults = EphemeralUserDefaults()
    let hotkeys: OfflineHotkeys
    let store: UserDefaultsSettingsStore
    let model: AppModel

    init() {
        permission.authorized = true
        hotkeys = OfflineHotkeys(permission, monitors)
        store = UserDefaultsSettingsStore(userDefaults: defaults.defaults)
        model = AppModel(
            settingsStore: store,
            keychainStore: InMemoryKeychainStore(initialKey: "test-key"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(),
            hotkeyController: hotkeys,
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            modifierPermissionProvider: permission,
            engineClient: engine,
            lingerTimerScheduler: FakeLingerTimerScheduler(),
            fnCheckScheduler: timer
        )
    }

    func start() throws -> FakeEngineSessionHandle {
        model.startSession()
        return try #require(engine.snapshotState().sessions.last)
    }

    func cleanup() {
        model.handleSystemSafetyEvent(.appWillTerminate)
        defaults.cleanup()
    }
}

@MainActor
struct FnHealthTests {
    private let key = UInt32(kVK_Function)
    private let f8 = HotkeyBinding(keyCode: UInt32(kVK_F8), carbonModifiers: 0)

    @Test func installationRequiresBothMonitorsAndStablePermission() {
        for (global, local, revoke) in [
            (false, false, false), (false, true, false), (true, false, false),
            (true, true, true), (true, true, false)
        ] {
            let permission = FakeModifierMonitoringPermissionProvider()
            permission.authorized = true
            let monitors = FakeFnMonitors()
            monitors.globalAvailable = global
            monitors.localAvailable = local
            let controller = CarbonHotkeyController(modifierPermissionProvider: permission, monitors: monitors)
            defer { controller.unregister() }
            var events: [Bool] = []
            monitors.duringInstall = { [weak monitors] in
                monitors?.global?(UInt32(kVK_Function), .function)
                if revoke { permission.authorized = false }
            }
            let result = controller.register(
                binding: .fn, onPressed: { events.append(true) }, onReleased: { events.append(false) }
            )
            #expect(events.isEmpty)
            if revoke {
                #expect(result == .permissionRequired)
            } else if global && local {
                #expect(result == .registered)
                #expect(monitors.live.count == 2)
                monitors.local?(key, .function)
                monitors.global?(key, .function)
                monitors.global?(key, [])
                #expect(events == [true, false])
            } else {
                guard case .failed = result else {
                    Issue.record("Partial Fn registration accepted")
                    continue
                }
            }
            if result != .registered {
                #expect(monitors.live.isEmpty)
                monitors.local?(key, .function)
                #expect(events.isEmpty)
            }
            controller.unregister()
            #expect(monitors.live.isEmpty)
        }
    }

    @Test func failedRecordingRestoresF8OnCancel() throws {
        let f = FnFixture()
        defer { f.cleanup() }
        f.model.setHotkeyBinding(f8)
        let session = try f.start()
        for (global, local) in [(true, false), (false, true), (false, false)] {
            f.monitors.globalAvailable = global
            f.monitors.localAvailable = local
            f.model.beginHotkeyRecording()
            f.model.handleRecordedKeyCandidate(.fn)
            #expect(f.model.isRecordingHotkey && f.monitors.live.isEmpty)
            #expect(f.store.load().hotkeyBinding == f8)
            f.model.cancelHotkeyRecording()
            #expect(f.model.hotkeyBinding == f8 && f.model.hotkeyRegistered)
            f.hotkeys.other.simulatePress()
            #expect(f.model.isPTTPressed)
            f.hotkeys.other.simulateRelease()
            #expect(!f.timer.hasPendingTimer && f.model.isSessionRunning)
        }
        #expect(session.commands() == [.down, .up, .down, .up, .down, .up])
        #expect(f.permission.opens == 0)
    }

    @Test func idleRevocationBlocksLocalPressBeforeTick() throws {
        let f = FnFixture()
        defer { f.cleanup() }
        let session = try f.start()
        f.permission.authorized = false
        f.monitors.local?(key, .function)
        #expect(session.attempts().isEmpty)
        f.timer.fire()
        f.timer.fire()
        #expect(!f.model.fnAuthorized && !f.model.hotkeyRegistered)
        #expect(f.model.isSessionRunning && session.attempts().isEmpty)
        #expect(f.monitors.live.isEmpty && f.permission.opens == 0)
    }

    @Test func heldRevocationReleasesOnceAndRetriesUntilFreshPress() throws {
        let f = FnFixture()
        defer { f.cleanup() }
        let session = try f.start()
        let old = try #require(f.monitors.global)
        old(key, .function)
        f.permission.authorized = false
        f.timer.fire()
        f.timer.fire()
        #expect(session.attempts() == [.down, .up])
        #expect(f.monitors.live.isEmpty && !f.model.isPTTPressed)
        f.permission.authorized = true
        f.monitors.localAvailable = false
        f.timer.fire()
        #expect(!f.model.hotkeyRegistered && f.monitors.live.isEmpty)
        #expect(f.model.isSessionRunning && f.timer.hasPendingTimer)
        let failed = try #require(f.monitors.global)
        f.monitors.held = true
        f.monitors.localAvailable = true
        f.timer.fire()
        #expect(f.model.hotkeyRegistered && f.monitors.live.count == 2)
        f.monitors.local?(key, .function)
        #expect(session.attempts() == [.down, .up])
        f.monitors.global?(key, [])
        old(key, .function)
        failed(key, .function)
        #expect(session.attempts() == [.down, .up])
        f.monitors.local?(key, .function)
        old(key, [])
        failed(key, [])
        #expect(session.attempts() == [.down, .up, .down])
        f.monitors.global?(key, [])
        #expect(session.attempts() == [.down, .up, .down, .up])
        #expect(f.permission.opens == 0 && !f.model.showFnPermissionAlert)
    }

    @Test(arguments: [false, true])
    func releaseFailureLocksAndStops(failLock: Bool) throws {
        let f = FnFixture()
        defer { f.cleanup() }
        let session = try f.start()
        session.setSendErrorProvider { command in
            command == .up || (failLock && command == .lock) ? EngineTransportError.writeFailed("test") : nil
        }
        f.monitors.global?(key, .function)
        f.permission.authorized = false
        f.timer.fire()
        #expect(session.attempts() == [.down, .up, .lock])
        #expect(session.terminationCount() == (failLock ? 1 : 0))
        #expect(!f.model.isSessionRunning && !f.timer.hasPendingTimer)
        f.permission.authorized = true
        f.model.refreshFnPermission()
        #expect(f.model.hotkeyRegistered && !f.model.isSessionRunning)
        #expect(f.engine.snapshotState().sessions.count == 1)
    }

    @Test func staleTicksCannotReplaceLiveCheckOrRestartMonitoring() throws {
        let f = FnFixture()
        defer { f.cleanup() }
        #expect(!f.timer.hasPendingTimer)
        _ = try f.start()
        #expect(f.timer.scheduledDurations == [0.5])
        let first = try #require(f.timer.pendingAction)
        f.timer.fire()
        let second = try #require(f.timer.pendingAction)
        f.model.beginHotkeyRecording()
        #expect(!f.timer.hasPendingTimer)
        second()
        #expect(!f.timer.hasPendingTimer)
        f.model.cancelHotkeyRecording()
        #expect(f.timer.hasPendingTimer)
        f.permission.authorized = false
        first()
        second()
        #expect(f.model.hotkeyRegistered)
        #expect(f.timer.scheduledDurations == [0.5, 0.5, 0.5])
        f.timer.fire()
        #expect(!f.model.hotkeyRegistered)
        f.permission.authorized = true
        f.timer.fire()
        let beforeStop = try #require(f.timer.pendingAction)
        f.model.stopSession()
        beforeStop()
        #expect(!f.timer.hasPendingTimer)
        let session = try f.start()
        f.permission.authorized = false
        beforeStop()
        #expect(f.model.hotkeyRegistered && f.timer.hasPendingTimer)
        f.permission.authorized = true
        f.model.setHotkeyBinding(f8)
        #expect(!f.timer.hasPendingTimer)
        f.model.setHotkeyBinding(.fn)
        let beforeLock = try #require(f.timer.pendingAction)
        f.monitors.global?(key, .function)
        f.model.restartSessionIfRunning()
        #expect(f.model.isPTTPressed)
        f.model.handleSystemSafetyEvent(.screenLocked)
        beforeLock()
        #expect(session.attempts() == [.down, .lock])
        #expect(!f.timer.hasPendingTimer && !f.model.isSessionRunning)
    }
}
