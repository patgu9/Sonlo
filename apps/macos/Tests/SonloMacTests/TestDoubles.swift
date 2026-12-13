import Foundation
@testable import SonloMacCore

final class InMemoryKeychainStore: KeychainStoring, @unchecked Sendable {
    private let lock = NSLock()
    private var storedKey: String?

    init(initialKey: String? = nil) {
        self.storedKey = initialKey
    }

    private var rejectWrites = false

    func setWriteFailure(_ enabled: Bool) {
        lock.withLock { rejectWrites = enabled }
    }

    func saveAPIKey(_ apiKey: String) throws {
        try lock.withLock {
            if rejectWrites { throw CocoaError(.fileWriteNoPermission) }
            storedKey = apiKey
        }
    }

    func loadAPIKey() throws -> String? {
        lock.withLock { storedKey }
    }

    func deleteAPIKey() throws {
        lock.withLock { storedKey = nil }
    }

    func hasAPIKey() -> Bool {
        lock.withLock { !(storedKey ?? "").isEmpty }
    }
}

final class FakeMicrophonePermissionProvider: MicrophonePermissionProviding, @unchecked Sendable {
    private let lock = NSLock()
    var state: MicrophoneAuthorizationState
    var grantOnRequest: Bool
    private(set) var requestCallCount: Int = 0
    private(set) var openSettingsCallCount: Int = 0

    init(state: MicrophoneAuthorizationState = .authorized, grantOnRequest: Bool = true) {
        self.state = state
        self.grantOnRequest = grantOnRequest
    }

    func authorizationState() -> MicrophoneAuthorizationState {
        lock.withLock { state }
    }

    func requestAccess() async -> Bool {
        lock.withLock {
            requestCallCount += 1
            if grantOnRequest {
                state = .authorized
                return true
            } else {
                state = .denied
                return false
            }
        }
    }

    func openSystemSettings() {
        lock.withLock { openSettingsCallCount += 1 }
    }
}

final class FakeHotkeyController: HotkeyControlling, @unchecked Sendable {
    @MainActor private(set) var registeredBindings: [HotkeyBinding] = []
    @MainActor private(set) var unregisterCount: Int = 0
    @MainActor var fnPermission: FakeModifierMonitoringPermissionProvider?
    @MainActor var shouldSucceed: Bool = true
    @MainActor var onBeforeUnregister: (@MainActor () -> Void)?
    @MainActor var onBeforeRegister: (@MainActor (HotkeyBinding) -> Void)?
    @MainActor private var onPressed: (@MainActor () -> Void)?
    @MainActor private var onReleased: (@MainActor () -> Void)?

    @MainActor
    func register(
        binding: HotkeyBinding,
        onPressed: @escaping @MainActor () -> Void,
        onReleased: @escaping @MainActor () -> Void
    ) -> HotkeyRegistrationResult {
        onBeforeRegister?(binding)
        if self.onPressed != nil || self.onReleased != nil {
            unregister()
        }
        if binding.isFnKey, fnPermission?.isAuthorized() == false { return .permissionRequired }
        guard shouldSucceed else { return .failed(osStatus: -9878) }
        registeredBindings.append(binding)
        self.onPressed = onPressed
        self.onReleased = onReleased
        return .registered
    }

    @MainActor
    func unregister() {
        onBeforeUnregister?()
        unregisterCount += 1
        onPressed = nil
        onReleased = nil
    }

    @MainActor
    func simulatePress() {
        onPressed?()
    }

    @MainActor
    func simulateRelease() {
        onReleased?()
    }
}

final class FakeLifecycleMonitor: SystemLifecycleMonitoring {
    @MainActor private var handler: (@MainActor (SystemSafetyEvent) -> Void)?
    @MainActor private(set) var started: Bool = false
    @MainActor private(set) var stopped: Bool = false

    @MainActor
    func start(handler: @escaping @MainActor (SystemSafetyEvent) -> Void) {
        started = true
        self.handler = handler
    }

    @MainActor
    func stop() {
        stopped = true
        handler = nil
    }

    @MainActor
    func emit(_ event: SystemSafetyEvent) {
        handler?(event)
    }
}

final class FakeEngineSessionHandle: EngineSessionHandling, @unchecked Sendable {
    let sessionID: UUID
    private let lock = NSLock()
    private(set) var sentCommands: [EngineCommand] = []
    private(set) var terminateCount: Int = 0
    private var sendErrorProvider: (@Sendable (EngineCommand) -> Error?)?
    private let notificationHandler: @Sendable (UUID, EngineSessionNotification) -> Void

    init(
        sessionID: UUID = UUID(),
        notificationHandler: @escaping @Sendable (UUID, EngineSessionNotification) -> Void
    ) {
        self.sessionID = sessionID
        self.notificationHandler = notificationHandler
    }

    func setSendErrorProvider(_ provider: (@Sendable (EngineCommand) -> Error?)?) {
        lock.withLock { sendErrorProvider = provider }
    }

    func send(_ command: EngineCommand) throws {
        let error = lock.withLock { () -> Error? in
            if let error = sendErrorProvider?(command) {
                return error
            }
            sentCommands.append(command)
            return nil
        }
        if let error {
            throw error
        }
    }

    func terminate() {
        lock.withLock { terminateCount += 1 }
    }

    func commands() -> [EngineCommand] {
        lock.withLock { sentCommands }
    }

    func terminationCount() -> Int {
        lock.withLock { terminateCount }
    }

    func emit(_ notification: EngineSessionNotification) {
        notificationHandler(sessionID, notification)
    }
}

final class FakeEngineClient: EngineClientControlling, @unchecked Sendable {
    private let lock = NSLock()
    var devicesResult: Result<FfiDeviceSnapshot, Error>
    var startError: Error?
    private(set) var queryDevicesCallCount: Int = 0
    private(set) var startedConfigurations: [EngineSessionConfiguration] = []
    private(set) var sessions: [FakeEngineSessionHandle] = []

    init(
        snapshot: FfiDeviceSnapshot = FfiDeviceSnapshot(
            platform: .macOs,
            physicalMics: [
                FfiAudioDevice(uid: "mic-1", name: "MacBook Pro Microphone", isDefault: true),
                FfiAudioDevice(uid: "mic-2", name: "USB Studio Mic", isDefault: false),
            ],
            virtualMicReady: true,
            defaultMicLoopback: false,
            outputRoute: .headphones,
            aecCapability: .macOsVoiceProcessingIo
        )
    ) {
        self.devicesResult = .success(snapshot)
    }

    func queryDevices() async throws -> FfiDeviceSnapshot {
        let result = lock.withLock { () -> Result<FfiDeviceSnapshot, Error> in
            queryDevicesCallCount += 1
            return devicesResult
        }
        return try result.get()
    }

    func startSession(
        configuration: EngineSessionConfiguration,
        onNotification: @escaping @Sendable (UUID, EngineSessionNotification) -> Void
    ) throws -> any EngineSessionHandling {
        try lock.withLock {
            if let startError {
                throw startError
            }
            startedConfigurations.append(configuration)
            let handle = FakeEngineSessionHandle(notificationHandler: onNotification)
            sessions.append(handle)
            return handle
        }
    }

    func snapshotState() -> (queryCount: Int, configs: [EngineSessionConfiguration], sessions: [FakeEngineSessionHandle]) {
        lock.withLock { (queryDevicesCallCount, startedConfigurations, sessions) }
    }
}

struct EphemeralUserDefaults {
    let suiteName: String
    let defaults: UserDefaults

    init() {
        let suite = "dev.sonlo.macos.tests.\(UUID().uuidString)"
        self.suiteName = suite
        let ud = UserDefaults(suiteName: suite)!
        ud.removePersistentDomain(forName: suite)
        self.defaults = ud
    }

    func cleanup() {
        defaults.removePersistentDomain(forName: suiteName)
    }
}

@MainActor
final class FakeLingerTimerScheduler: LingerTimerScheduling {
    private(set) var scheduledDurations: [TimeInterval] = []
    private(set) var cancelCount: Int = 0
    private var pendingAction: (@MainActor () -> Void)?

    var hasPendingTimer: Bool {
        pendingAction != nil
    }

    func schedule(after seconds: TimeInterval, action: @escaping @MainActor () -> Void) {
        scheduledDurations.append(seconds)
        pendingAction = action
    }

    func cancel() {
        cancelCount += 1
        pendingAction = nil
    }

    func fire() {
        guard let action = pendingAction else { return }
        pendingAction = nil
        action()
    }
}

@MainActor
final class FakeHotkeyConflictChecker: HotkeyConflictChecking {
    var conflicts: [HotkeyBinding: HotkeyConflict] = [:]

    func checkConflict(for binding: HotkeyBinding) -> HotkeyConflict? {
        conflicts[binding]
    }
}

struct FakeFnKeyUsageProvider: FnKeyUsageProviding {
    let usage: Int?
    func fnUsageType() -> Int? { usage }
}

final class FakeModifierMonitoringPermissionProvider: ModifierMonitoringPermissionProviding, @unchecked Sendable {
    var authorized = false
    private(set) var checks = 0
    @MainActor private(set) var opens = 0

    func isAuthorized() -> Bool {
        checks += 1
        return authorized
    }

    @MainActor func openSystemSettings() { opens += 1 }
}
