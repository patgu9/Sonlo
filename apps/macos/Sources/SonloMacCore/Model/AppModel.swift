import AppKit
import Combine
import Foundation

public struct TranscriptState: Equatable, Sendable {
    public var turnGen: UInt64
    public var inputText: String
    public var outputText: String
    public var inputLanguageCode: String?
    public var outputLanguageCode: String?
    public var isInputFinished: Bool
    public var isOutputFinished: Bool

    public init(
        turnGen: UInt64 = 0,
        inputText: String = "",
        outputText: String = "",
        inputLanguageCode: String? = nil,
        outputLanguageCode: String? = nil,
        isInputFinished: Bool = false,
        isOutputFinished: Bool = false
    ) {
        self.turnGen = turnGen
        self.inputText = inputText
        self.outputText = outputText
        self.inputLanguageCode = inputLanguageCode
        self.outputLanguageCode = outputLanguageCode
        self.isInputFinished = isInputFinished
        self.isOutputFinished = isOutputFinished
    }

    public var hasContent: Bool {
        !inputText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            || !outputText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
}

public enum SessionFailureMapper {
    public static func chineseMessage(forSafeCode code: String) -> String {
        switch code {
        case "missing_api_key", "api_key_missing":
            return "缺少 Gemini API 密钥，请在「接口与密钥」中保存有效密钥。"
        case "invalid_api_key", "auth_failed", "unauthorized":
            return "Gemini API 鉴权失败，请检查钥匙串中的 API 密钥是否有效。"
        case "mic_permission_denied", "permission_denied", "mic_permission_missing":
            return "麦克风权限被拒绝，请在系统设置中授权 Sonlo 使用麦克风。"
        case "input_monitoring_not_ready":
            return "输入监听权限尚未就绪，请在系统设置中开启后重试。"
        case "virtual_mic_not_ready", "missing_virtual_mic":
            return "Sonlo 虚拟麦克风尚未就绪，请前往「权限与设备」查看恢复指引。"
        case "input_device_not_found", "mic_not_found", "no_valid_physical_mic":
            return "所选物理麦克风不可用，请刷新设备列表或切换回系统默认麦克风。"
        case "loopback_detected", "default_mic_loopback":
            return "检测到默认麦克风指向虚拟环回设备，请选择真实的物理麦克风以避免啸叫。"
        case "connection_failed", "network_error", "websocket_error":
            return "无法连接到 Gemini Live 服务，请检查网络连接后重试。"
        case "connection_degraded":
            return "网络连接不稳定，正在自动重连，必要时将切换为原声直通。"
        case "invalid_target_lang", "unsupported_language", "target_language_missing":
            return "当前目标语言不受支持，请重新选择目标语言。"
        case "already_running":
            return "翻译会话已在运行中。"
        case "not_running":
            return "当前翻译会话未在运行，请重新启动会话。"
        case "invalid_config":
            return "会话配置无效，请检查 Gemini API 密钥、目标语言与音频设置后重试。"
        case "runtime_error":
            return "翻译引擎运行异常，请检查网络连接与 API 密钥后重新启动会话。"
        case "audio_error":
            return "音频设备初始化或采集失败，请前往「权限与设备」检查麦克风与虚拟麦克风状态。"
        case "invalid_command":
            return "应用与翻译引擎通信异常，请重新启动会话。"
        case "engine_init_failed":
            return "翻译引擎初始化失败，请前往「权限与设备」检查音频驱动状态并重试。"
        case "engine_not_found":
            return "未找到内置的 sonlo-engine 引擎组件，请重新打包或检查应用完整性。"
        case "session_error":
            return "翻译会话发生异常，请检查网络连接、API 密钥与音频设备后重新启动会话。"
        case "hotkey_unbound":
            return "按住说话快捷键未绑定，请先在「总览」中切换为可用组合键后再启动会话。"
        default:
            return "翻译引擎发生异常，请检查网络、密钥与音频设备后重新启动会话。"
        }
    }

    public static func chineseConnectionDegradedMessage(forSafeCode code: String) -> String {
        switch code {
        case "connection_degraded":
            return "网络连接不稳定，正在自动重连，必要时将切换为原声直通。"
        case "connection_failed", "network_error", "websocket_error":
            return chineseMessage(forSafeCode: code)
        default:
            return "网络连接不稳定，正在尝试自动重连，请检查网络环境。"
        }
    }
}

@MainActor
public final class AppModel: ObservableObject {
    public static let defaultCaptionLingerDuration: TimeInterval = 6.0

    @Published public var selectedSection: SettingsSection = .general

    @Published public private(set) var targetLanguage: String
    @Published public private(set) var selectedInputDeviceName: String?
    @Published public private(set) var monitorSpeakers: Bool
    @Published public private(set) var hotkeyPreset: HotkeyPreset
    @Published public private(set) var hideHUDWhenIdle: Bool = false
    @Published public private(set) var hotkeyRegistered: Bool = false
    @Published public private(set) var isCaptionLingering: Bool = false

    @Published public private(set) var hasAPIKey: Bool = false
    @Published public private(set) var microphonePermission: MicrophoneAuthorizationState = .notDetermined

    @Published public private(set) var deviceSnapshot: FfiDeviceSnapshot? = nil
    @Published public private(set) var isRefreshingDevices: Bool = false

    @Published public private(set) var transportState: TransportState = .disconnected
    @Published public private(set) var statusLabel: String = TransportState.disconnected.canonicalLabel
    @Published public private(set) var isSessionRunning: Bool = false
    @Published public private(set) var isPTTPressed: Bool = false
    @Published public private(set) var activeRouteSummary: String? = nil
    @Published public private(set) var activeAECStatus: String? = nil
    @Published public private(set) var turnsCompleted: Int = 0
    @Published public private(set) var transcript: TranscriptState = TranscriptState()
    @Published public private(set) var connectionDegradedMessage: String? = nil
    @Published public private(set) var lastErrorMessage: String? = nil
    @Published public private(set) var lastNoticeMessage: String? = nil

    private let settingsStore: any SettingsStoring
    private let keychainStore: any KeychainStoring
    private let microphonePermissionProvider: any MicrophonePermissionProviding
    private let hotkeyController: any HotkeyControlling
    private let engineClient: any EngineClientControlling
    private let lingerTimerScheduler: any LingerTimerScheduling
    private let captionLingerDuration: TimeInterval

    private var activeSession: (any EngineSessionHandling)?
    private var activeSessionID: UUID?

    public var hudPresentationMode: HUDPresentationMode {
        isSessionRunning && transportState.isSessionActive ? .liveCaption : .hidden
    }

    public var shouldShowHUD: Bool {
        hudPresentationMode != .hidden
    }

    public var needsSessionRestartForAudioChange: Bool {
        false
    }

    public var missingPrerequisites: [SetupPrerequisite] {
        []
    }

    public var firstMissingPrerequisiteSection: SettingsSection? {
        nil
    }

    public var needsAudioOutputAdvisory: Bool {
        false
    }

    public var virtualMicReady: Bool {
        deviceSnapshot?.virtualMicReady ?? false
    }

    public var physicalMics: [FfiAudioDevice] {
        deviceSnapshot?.physicalMics ?? []
    }

    public var canStartSession: Bool {
        hasAPIKey && microphonePermission == .authorized && hotkeyRegistered
    }

    public init(
        settingsStore: any SettingsStoring = UserDefaultsSettingsStore(),
        keychainStore: any KeychainStoring = SystemKeychainStore(),
        microphonePermissionProvider: any MicrophonePermissionProviding = SystemMicrophonePermissionProvider(),
        hotkeyController: any HotkeyControlling = CarbonHotkeyController(),
        engineClient: any EngineClientControlling = ProcessEngineClient(),
        lingerTimerScheduler: any LingerTimerScheduling = MainQueueLingerTimerScheduler(),
        captionLingerDuration: TimeInterval = AppModel.defaultCaptionLingerDuration
    ) {
        self.settingsStore = settingsStore
        self.keychainStore = keychainStore
        self.microphonePermissionProvider = microphonePermissionProvider
        self.hotkeyController = hotkeyController
        self.engineClient = engineClient
        self.lingerTimerScheduler = lingerTimerScheduler
        self.captionLingerDuration = captionLingerDuration

        let persisted = settingsStore.load()
        self.targetLanguage = LanguageCatalog.normalize(persisted.targetLanguage) ?? LanguageCatalog.defaultCode
        self.selectedInputDeviceName = persisted.selectedInputDeviceName
        self.monitorSpeakers = persisted.monitorSpeakers
        self.hotkeyPreset = persisted.hotkeyPreset

        self.hasAPIKey = keychainStore.hasAPIKey()
        self.microphonePermission = microphonePermissionProvider.authorizationState()
        self.transportState = .disconnected
        self.statusLabel = TransportState.disconnected.canonicalLabel

        registerCurrentHotkey()
    }

    public func refreshPermissionStatus() {
        microphonePermission = microphonePermissionProvider.authorizationState()
    }

    public func requestMicrophonePermission() async {
        let granted = await microphonePermissionProvider.requestAccess()
        microphonePermission = microphonePermissionProvider.authorizationState()
        if granted {
            lastErrorMessage = nil
            lastNoticeMessage = "麦克风权限已授权。"
        } else {
            lastErrorMessage = "未能获得麦克风权限，请在系统设置中手动开启。"
        }
    }

    public func openMicrophoneSystemSettings() {
        microphonePermissionProvider.openSystemSettings()
    }

    public func openAudioMIDISetup() {
        let url = URL(fileURLWithPath: "/System/Applications/Utilities/Audio MIDI Setup.app")
        NSWorkspace.shared.open(url)
    }

    private static let holdLanguageChangeBlockedMessage = "按住说话期间无法切换目标语言，请先松开快捷键后再切换。"

    public func setTargetLanguage(_ code: String) {
        guard let normalized = LanguageCatalog.normalize(code) else { return }
        guard normalized != targetLanguage else { return }
        if isPTTPressed {
            lastNoticeMessage = nil
            lastErrorMessage = Self.holdLanguageChangeBlockedMessage
            return
        }
        targetLanguage = normalized
        persistSettings()

        if isSessionRunning {
            stopSession()
            startSession()
        } else if lastErrorMessage == Self.holdLanguageChangeBlockedMessage {
            lastErrorMessage = nil
        }
    }

    public func setSelectedInputDevice(_ deviceName: String?) {
        if let deviceName, !deviceName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            selectedInputDeviceName = deviceName
        } else {
            selectedInputDeviceName = nil
        }
        persistSettings()
    }

    public func setMonitorSpeakers(_ enabled: Bool) {
        monitorSpeakers = enabled
        persistSettings()
    }

    public func setHideHUDWhenIdle(_ hidden: Bool) {
        _ = hidden
    }

    public func requestStartOrRouteToSetup() -> SettingsSection? {
        nil
    }

    public func restartSessionIfRunning() {}

    public func setHotkeyPreset(_ preset: HotkeyPreset) {
        if isPTTPressed {
            handleHotkeyReleased()
        }

        hotkeyPreset = preset
        persistSettings()
        registerCurrentHotkey()

        let unboundMessage = SessionFailureMapper.chineseMessage(forSafeCode: "hotkey_unbound")
        if !hotkeyRegistered {
            if activeSession != nil {
                stopSession()
            }
            lastErrorMessage = unboundMessage
        } else if lastErrorMessage == unboundMessage {
            lastErrorMessage = nil
        }
    }

    public func saveAPIKey(_ rawKey: String) {
        let trimmed = rawKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            lastErrorMessage = "请输入有效的 Gemini API 密钥。"
            return
        }
        do {
            try keychainStore.saveAPIKey(trimmed)
            hasAPIKey = keychainStore.hasAPIKey()
            lastErrorMessage = nil
            lastNoticeMessage = "Gemini API 密钥已安全保存至系统钥匙串。"
        } catch {
            lastErrorMessage = "保存密钥至钥匙串失败，请稍后重试。"
        }
    }

    public func deleteAPIKey() {
        do {
            try keychainStore.deleteAPIKey()
            hasAPIKey = keychainStore.hasAPIKey()
            lastErrorMessage = nil
            lastNoticeMessage = "已从系统钥匙串删除 Gemini API 密钥。"
        } catch {
            lastErrorMessage = "删除钥匙串中的密钥失败，请稍后重试。"
        }
    }

    public func refreshDevices() async {
        guard !isRefreshingDevices else { return }
        isRefreshingDevices = true
        defer { isRefreshingDevices = false }

        do {
            let snapshot = try await engineClient.queryDevices()
            deviceSnapshot = snapshot
            lastErrorMessage = nil
        } catch let error as EngineTransportError {
            switch error {
            case .executableNotFound:
                lastErrorMessage = SessionFailureMapper.chineseMessage(forSafeCode: "engine_not_found")
            case let .deviceQueryFailed(code):
                lastErrorMessage = SessionFailureMapper.chineseMessage(forSafeCode: code)
            default:
                lastErrorMessage = "刷新音频设备状态失败，请确认 sonlo-engine 可用后重试。"
            }
        } catch {
            lastErrorMessage = "刷新音频设备状态失败，请稍后重试。"
        }
    }

    public func startSession() {
        refreshPermissionStatus()
        guard microphonePermission == .authorized else {
            lastErrorMessage = "尚未授予麦克风权限，请前往「权限与设备」开启麦克风访问。"
            return
        }

        if !hotkeyRegistered {
            registerCurrentHotkey()
        }
        guard hotkeyRegistered else {
            lastErrorMessage = SessionFailureMapper.chineseMessage(forSafeCode: "hotkey_unbound")
            return
        }

        let apiKey: String
        do {
            guard let loaded = try keychainStore.loadAPIKey(),
                  !loaded.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else {
                hasAPIKey = false
                lastErrorMessage = SessionFailureMapper.chineseMessage(forSafeCode: "missing_api_key")
                return
            }
            apiKey = loaded
            hasAPIKey = true
        } catch {
            lastErrorMessage = "读取系统钥匙串中的 Gemini API 密钥失败。"
            return
        }

        if activeSession != nil {
            stopSession()
        }

        lastErrorMessage = nil
        lastNoticeMessage = nil
        connectionDegradedMessage = nil
        activeRouteSummary = nil
        activeAECStatus = nil
        turnsCompleted = 0
        isPTTPressed = false
        transcript = TranscriptState()

        let configuration = EngineSessionConfiguration(
            apiKey: apiKey,
            targetLang: targetLanguage,
            inputDevice: selectedInputDeviceName,
            monitorSpeakers: monitorSpeakers
        )

        do {
            let handle = try engineClient.startSession(configuration: configuration) { [weak self] sessionID, notification in
                Task { @MainActor [weak self] in
                    self?.handleSessionNotification(sessionID: sessionID, notification: notification)
                }
            }
            activeSession = handle
            activeSessionID = handle.sessionID
            isSessionRunning = true
            transportState = .connecting
            statusLabel = TransportState.connecting.canonicalLabel
        } catch let error as EngineTransportError {
            resetSessionState()
            switch error {
            case .executableNotFound:
                lastErrorMessage = SessionFailureMapper.chineseMessage(forSafeCode: "engine_not_found")
            default:
                lastErrorMessage = "启动翻译引擎失败，请稍后重试。"
            }
        } catch {
            resetSessionState()
            lastErrorMessage = "启动翻译引擎失败，请稍后重试。"
        }
    }

    public func stopSession() {
        guard let session = activeSession else {
            resetSessionState()
            return
        }
        closeSession(session, command: .stop)
    }

    public func toggleSession() {
        if isSessionRunning {
            stopSession()
        } else {
            startSession()
        }
    }

    public func handleHotkeyPressed() {
        guard isSessionRunning, let session = activeSession, !isPTTPressed else { return }
        isPTTPressed = true
        do {
            try session.send(.down)
        } catch {
            closeSession(session, command: .stop)
            lastErrorMessage = "发送按住说话指令失败，已自动停止会话。"
        }
    }

    public func handleHotkeyReleased() {
        guard isPTTPressed else { return }
        isPTTPressed = false
        guard isSessionRunning, let session = activeSession else { return }
        do {
            try session.send(.up)
        } catch {
            closeSession(session, command: .lock)
            lastErrorMessage = "释放按住说话指令发送失败，已自动停止会话并静音。"
        }
    }

    public func handleSystemSafetyEvent(_ event: SystemSafetyEvent) {
        let wasPressed = isPTTPressed
        isPTTPressed = false

        guard let session = activeSession else {
            if event == .appWillTerminate {
                hotkeyController.unregister()
                hotkeyRegistered = false
            }
            return
        }

        resetSessionState()

        switch event {
        case .screenLocked, .systemSleep, .userSessionResigned:
            do {
                try session.send(.lock)
            } catch {
                session.terminate()
            }
            lastNoticeMessage = "系统已锁定或休眠，翻译会话已自动停止并静音。"
        case .appWillTerminate:
            do {
                try session.send(wasPressed ? .lock : .stop)
            } catch {
                session.terminate()
            }
            hotkeyController.unregister()
            hotkeyRegistered = false
        }
    }

    public func clearBannerMessages() {
        lastErrorMessage = nil
        lastNoticeMessage = nil
    }

    private func persistSettings() {
        settingsStore.save(
            PersistedSettings(
                targetLanguage: targetLanguage,
                selectedInputDeviceName: selectedInputDeviceName,
                monitorSpeakers: monitorSpeakers,
                hotkeyPreset: hotkeyPreset
            )
        )
    }

    private func registerCurrentHotkey() {
        hotkeyRegistered = hotkeyController.register(
            preset: hotkeyPreset,
            onPressed: { [weak self] in
                self?.handleHotkeyPressed()
            },
            onReleased: { [weak self] in
                self?.handleHotkeyReleased()
            }
        )
    }

    private func closeSession(_ session: any EngineSessionHandling, command: EngineCommand) {
        resetSessionState()
        do {
            try session.send(command)
        } catch {
            session.terminate()
        }
    }

    private func resetSessionState() {
        activeSession = nil
        activeSessionID = nil
        isSessionRunning = false
        isPTTPressed = false
        transportState = .disconnected
        statusLabel = TransportState.disconnected.canonicalLabel
        activeRouteSummary = nil
        activeAECStatus = nil
        connectionDegradedMessage = nil
    }

    private func handleSessionNotification(sessionID: UUID, notification: EngineSessionNotification) {
        guard sessionID == activeSessionID else { return }

        switch notification {
        case let .message(message):
            handleIncomingMessage(message)
        case let .terminated(exitCode):
            let wasRunning = isSessionRunning
            resetSessionState()
            if wasRunning && exitCode != 0 {
                lastErrorMessage = "翻译引擎意外退出（状态码：\(exitCode)），请重新启动会话。"
            }
        }
    }

    private func handleIncomingMessage(_ message: EngineIncomingMessage) {
        switch message {
        case let .devices(snapshot):
            deviceSnapshot = snapshot

        case let .failure(code):
            let wasPressed = isPTTPressed
            if let session = activeSession {
                closeSession(session, command: wasPressed ? .lock : .stop)
            } else {
                resetSessionState()
            }
            lastErrorMessage = SessionFailureMapper.chineseMessage(forSafeCode: code)

        case let .event(event):
            handleAppEvent(event)
        }
    }

    private func handleAppEvent(_ event: FfiAppEvent) {
        switch event {
        case let .sessionReady(targetLang, route, aecStatus):
            if let normalized = LanguageCatalog.normalize(targetLang) {
                targetLanguage = normalized
            }
            activeRouteSummary = route
            activeAECStatus = aecStatus
            if transportState == .connecting {
                transportState = .ready
                statusLabel = TransportState.ready.canonicalLabel
            }

        case let .stateChanged(state, stateLabel, targetLang):
            transportState = state
            self.statusLabel = stateLabel.isEmpty ? state.canonicalLabel : stateLabel
            if let normalized = LanguageCatalog.normalize(targetLang) {
                targetLanguage = normalized
            }
            if state == .disconnected {
                isPTTPressed = false
            }

        case let .languageChanged(targetLang, _):
            if let normalized = LanguageCatalog.normalize(targetLang) {
                targetLanguage = normalized
                persistSettings()
            }

        case let .transcriptUpdate(turnGen, isInput, text, languageCode, finished):
            guard turnGen >= transcript.turnGen else { return }
            if turnGen > transcript.turnGen {
                transcript = TranscriptState(turnGen: turnGen)
            }
            if isInput {
                transcript.inputText = text
                transcript.inputLanguageCode = languageCode
                transcript.isInputFinished = finished
            } else {
                transcript.outputText = text
                transcript.outputLanguageCode = languageCode
                transcript.isOutputFinished = finished
            }

        case let .turnCompleted(turnGen, turnsCompleted):
            guard turnGen >= transcript.turnGen else { return }
            self.turnsCompleted = turnsCompleted

        case let .screenLockReleased(state):
            isPTTPressed = false
            transportState = state
            statusLabel = state.canonicalLabel
            if state == .disconnected {
                resetSessionState()
            }

        case let .connectionStatus(degraded, message):
            connectionDegradedMessage = degraded
                ? SessionFailureMapper.chineseConnectionDegradedMessage(forSafeCode: message)
                : nil

        case let .error(message):
            lastErrorMessage = SessionFailureMapper.chineseMessage(forSafeCode: message)

        case let .sessionStopped(turnsCompleted):
            self.turnsCompleted = turnsCompleted
            if let session = activeSession {
                closeSession(session, command: .stop)
            } else {
                resetSessionState()
            }
        }
    }
}
