import AppKit
import Foundation
import Observation

@MainActor
@Observable
public final class AppModel {
    private struct ActiveSessionAudioConfig: Equatable {
        let inputDevice: String?
        let monitorSpeakers: Bool
    }

    public static let defaultCaptionLingerDuration: TimeInterval = 6.0

    public var selectedSection: SettingsSection = .general {
        didSet {
            if oldValue != selectedSection {
                voicePage.refresh(self)
                cancelHotkeyRecording()
            }
        }
    }

    public private(set) var targetLanguage: String
    public private(set) var selectedInputDeviceName: String?
    public private(set) var monitorSpeakers: Bool
    public private(set) var hotkeyBinding: HotkeyBinding
    public private(set) var hotkeyConflict: HotkeyConflict?
    public private(set) var hotkeyRecordingStatus: HotkeyRecordingStatus = .idle
    public var isRecordingHotkey: Bool { hotkeyRecordingStatus != .idle }
    public private(set) var hideHUDWhenIdle: Bool
    public private(set) var fnAuthorized = false
    var showFnPermissionAlert = false
    public private(set) var hotkeyRegistered: Bool = false
    public private(set) var isCaptionLingering: Bool = false

    public private(set) var enabledModels: Set<TranslationModel> = []
    public private(set) var defaultModel: TranslationModel?

    public private(set) var hasAPIKey: Bool = false
    public private(set) var microphonePermission: MicrophoneAuthorizationState = .notDetermined

    public private(set) var deviceSnapshot: FfiDeviceSnapshot? = nil
    public private(set) var isRefreshingDevices: Bool = false

    public private(set) var transportState: TransportState = .disconnected
    public private(set) var statusLabel: String = TransportState.disconnected.canonicalLabel
    public private(set) var isSessionRunning: Bool = false
    public private(set) var isPTTPressed: Bool = false
    public private(set) var activeRouteSummary: String? = nil
    public private(set) var activeAECStatus: String? = nil
    public private(set) var turnsCompleted: Int = 0
    public private(set) var transcript: TranscriptState = TranscriptState()
    public private(set) var connectionDegradedMessage: String? = nil
    public private(set) var lastErrorMessage: String? = nil
    public private(set) var lastNoticeMessage: String? = nil

    private var activeSessionAudioConfig: ActiveSessionAudioConfig? = nil

    @ObservationIgnored private let settingsStore: any SettingsStoring
    @ObservationIgnored private let keychainStore: any KeychainStoring
    @ObservationIgnored private let microphonePermissionProvider: any MicrophonePermissionProviding
    @ObservationIgnored private let modifierPermissionProvider: any ModifierMonitoringPermissionProviding
    @ObservationIgnored private let hotkeyConflictChecker: any HotkeyConflictChecking
    @ObservationIgnored private var suspendedHotkeyForRecording = false
    @ObservationIgnored private var registrationID = UUID()
    @ObservationIgnored private let hotkeyController: any HotkeyControlling
    @ObservationIgnored private let engineClient: any EngineClientControlling
    @ObservationIgnored private let lingerTimerScheduler: any LingerTimerScheduling
    @ObservationIgnored private let captionLingerDuration: TimeInterval

    @ObservationIgnored private var activeSession: (any EngineSessionHandling)?
    @ObservationIgnored private var activeSessionID: UUID?

    private static let holdLanguageChangeBlockedMessage = "按住说话期间无法切换目标语言，请先松开快捷键后再切换。"
    private static let holdRestartBlockedMessage = "按住说话期间无法重启会话，请先松开快捷键后再试。"

    public var targetLanguageBinding: String {
        get { targetLanguage }
        set { setTargetLanguage(newValue) }
    }

    public var selectedInputDeviceSelection: String {
        get { selectedInputDeviceName ?? "" }
        set { setSelectedInputDevice(newValue.isEmpty ? nil : newValue) }
    }

    public var monitorSpeakersBinding: Bool {
        get { monitorSpeakers }
        set { setMonitorSpeakers(newValue) }
    }

    public var hideHUDWhenIdleBinding: Bool {
        get { hideHUDWhenIdle }
        set { setHideHUDWhenIdle(newValue) }
    }

    public var missingPrerequisites: [SetupPrerequisite] {
        var missing: [SetupPrerequisite] = []
        if microphonePermission != .authorized {
            missing.append(.microphonePermission)
        }
        if !hasAPIKey {
            missing.append(.apiKey)
        }
        if !hotkeyRegistered {
            missing.append(.hotkey)
        }
        return missing
    }

    public var firstMissingPrerequisiteSection: SettingsSection? {
        missingPrerequisites.first?.targetSection
    }

    public var needsAudioOutputAdvisory: Bool {
        deviceSnapshot != nil && !virtualMicReady && !monitorSpeakers
    }

    public var needsSessionRestartForAudioChange: Bool {
        guard isSessionRunning, let active = activeSessionAudioConfig else { return false }
        return active.inputDevice != selectedInputDeviceName || active.monitorSpeakers != monitorSpeakers
    }

    public var hudPresentationMode: HUDPresentationMode {
        guard isSessionRunning, transportState.isSessionActive else {
            return .hidden
        }
        if transportState.isLiveSpeaking || isPTTPressed || (isCaptionLingering && transcript.hasContent) {
            return .liveCaption
        }
        if !hideHUDWhenIdle || (connectionDegradedMessage?.isEmpty == false) {
            return .compactPill
        }
        return .hidden
    }

    public var shouldShowHUD: Bool {
        hudPresentationMode != .hidden
    }

    public var virtualMicReady: Bool {
        deviceSnapshot?.virtualMicReady ?? false
    }

    public var physicalMics: [FfiAudioDevice] {
        deviceSnapshot?.physicalMics ?? []
    }

    public var canStartSession: Bool {
        missingPrerequisites.isEmpty
    }

    public init(
        settingsStore: any SettingsStoring = UserDefaultsSettingsStore(),
        keychainStore: any KeychainStoring = SystemKeychainStore(),
        microphonePermissionProvider: any MicrophonePermissionProviding = SystemMicrophonePermissionProvider(),
        hotkeyController: any HotkeyControlling = CarbonHotkeyController(),
        hotkeyConflictChecker: any HotkeyConflictChecking = SystemHotkeyConflictChecker(),
        modifierPermissionProvider: any ModifierMonitoringPermissionProviding = SystemModifierMonitoringPermissionProvider(),
        engineClient: any EngineClientControlling = ProcessEngineClient(),
        lingerTimerScheduler: any LingerTimerScheduling = MainQueueLingerTimerScheduler(),
        captionLingerDuration: TimeInterval = AppModel.defaultCaptionLingerDuration
    ) {
        self.settingsStore = settingsStore
        self.keychainStore = keychainStore
        self.microphonePermissionProvider = microphonePermissionProvider
        self.modifierPermissionProvider = modifierPermissionProvider
        self.hotkeyController = hotkeyController
        self.hotkeyConflictChecker = hotkeyConflictChecker
        self.engineClient = engineClient
        self.lingerTimerScheduler = lingerTimerScheduler
        self.captionLingerDuration = captionLingerDuration

        let persisted = settingsStore.load()
        geminiVoice = persisted.geminiVoice
        self.targetLanguage = LanguageCatalog.normalize(persisted.targetLanguage) ?? LanguageCatalog.defaultCode
        self.selectedInputDeviceName = persisted.selectedInputDeviceName
        self.monitorSpeakers = persisted.monitorSpeakers
        self.hotkeyBinding = persisted.hotkeyBinding
        self.fnAuthorized = modifierPermissionProvider.isAuthorized()
        self.hideHUDWhenIdle = persisted.hideHUDWhenIdle

        self.hasAPIKey = keychainStore.hasAPIKey()
        self.microphonePermission = microphonePermissionProvider.authorizationState()
        self.transportState = .disconnected
        self.statusLabel = TransportState.disconnected.canonicalLabel

        if hasAPIKey {
            restoreModels(persisted)
        }
        registerCurrentHotkey(reportFailure: false)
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

    private func restoreModels(_ settings: PersistedSettings) {
        enabledModels = settings.enabledModels.isEmpty ? Set(TranslationModel.allCases) : settings.enabledModels
        defaultModel = settings.defaultModel ?? .livePrompt
    }

    var voicePage = VoicePageState()
    public private(set) var geminiVoice: GeminiVoice?

    public func setVoice(_ voice: GeminiVoice?) {
        voicePage.stop()
        geminiVoice = voice
        persistSettings()
    }

    func loadVoices(using catalog: GeminiVoiceCatalog = GeminiVoiceCatalog()) async throws -> [VoiceEntry] {
        guard let key = try? keychainStore.loadAPIKey(),
              !key.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw VoiceCatalogError.missingKey
        }
        return try await catalog.fetch(key: key)
    }

    public func setDefaultModel(_ model: TranslationModel) {
        guard enabledModels.contains(model), model != defaultModel else { return }
        guard !isPTTPressed else {
            lastNoticeMessage = nil
            lastErrorMessage = "请先松开说话快捷键，再切换翻译模型。"
            return
        }
        defaultModel = model
        voicePage.refresh(self)
        persistSettings()
        restartSessionIfRunning()
    }

    public func setModelEnabled(_ model: TranslationModel, enabled: Bool) {
        guard hasAPIKey, enabledModels.contains(model) != enabled else { return }
        if enabled {
            enabledModels.insert(model)
            if defaultModel == nil { defaultModel = model }
        } else {
            guard model != defaultModel else {
                lastNoticeMessage = "请先将其他模型设为默认，再关闭此模型。"
                return
            }
            enabledModels.remove(model)
        }
        persistSettings()
    }

    private func clearModels() {
        hasAPIKey = false
        enabledModels = []
        defaultModel = nil
        voicePage.refresh(self)
        persistSettings()
    }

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
        guard hideHUDWhenIdle != hidden else { return }
        hideHUDWhenIdle = hidden
        persistSettings()
    }

    public func refreshFnPermission() {
        fnAuthorized = modifierPermissionProvider.isAuthorized()
        guard hotkeyBinding.isFnKey, !isRecordingHotkey else { return }
        if !fnAuthorized {
            if hotkeyRegistered {
                if isPTTPressed { handleHotkeyReleased() }
                registrationID = UUID()
                hotkeyController.unregister()
                hotkeyRegistered = false
            }
            hotkeyConflict = .permissionRequired
        } else if !hotkeyRegistered {
            registerCurrentHotkey(reportFailure: false)
        }
    }

    private func canRecord(_ candidate: HotkeyBinding) -> Bool {
        guard candidate.isFnKey else { return true }
        fnAuthorized = modifierPermissionProvider.isAuthorized()
        guard fnAuthorized else {
            rejectUnauthorizedFn()
            return false
        }
        return true
    }

    private func rejectUnauthorizedFn() {
        fnAuthorized = false
        cancelHotkeyRecording()
        showFnPermissionAlert = true
    }

    public func resetHotkeyToDefault() {
        setHotkeyBinding(.defaultBinding)
    }

    public func openHotkeyPermissionSettings() {
        modifierPermissionProvider.openSystemSettings()
    }

    public func setHotkeyBinding(_ binding: HotkeyBinding) {
        if binding.isFnKey {
            guard canRecord(binding) else { return }
            beginHotkeyRecording()
            handleRecordedKeyCandidate(binding)
            return
        }
        endRecording()
        if isPTTPressed { handleHotkeyReleased() }
        hotkeyBinding = binding
        persistSettings()
        registerCurrentHotkey()
    }

    public func beginHotkeyRecording() {
        if isPTTPressed { handleHotkeyReleased() }
        if !suspendedHotkeyForRecording {
            registrationID = UUID()
            hotkeyController.unregister()
            suspendedHotkeyForRecording = true
        }
        hotkeyRecordingStatus = .listening(liveModifierSymbols: [])
    }

    public func updateRecordingModifierSymbols(_ symbols: [String]) {
        guard case .listening = hotkeyRecordingStatus else { return }
        hotkeyRecordingStatus = .listening(liveModifierSymbols: symbols)
    }

    public func handleRecordedKeyCandidate(_ candidate: HotkeyBinding) {
        guard isRecordingHotkey, candidate.isFnKey || !candidate.isModifierOnlyKey else { return }
        guard candidate.isValidForPushToTalk else {
            hotkeyRecordingStatus = .validationError(message: "请加修饰键")
            return
        }
        guard canRecord(candidate) else { return }
        if let conflict = hotkeyConflictChecker.checkConflict(for: candidate) {
            hotkeyRecordingStatus = conflict.severity == .blocking
                ? .blockingConflict(candidate: candidate, conflict: conflict)
                : .pendingWarningConfirmation(candidate: candidate, conflict: conflict)
        } else {
            applyRecordedHotkey(candidate, warning: nil)
        }
    }

    public func confirmPendingHotkeyWarning() {
        guard case let .pendingWarningConfirmation(candidate, conflict) = hotkeyRecordingStatus else { return }
        guard canRecord(candidate) else { return }
        applyRecordedHotkey(candidate, warning: conflict)
    }

    private func applyRecordedHotkey(_ candidate: HotkeyBinding, warning: HotkeyConflict?) {
        switch register(candidate) {
        case .permissionRequired:
            rejectUnauthorizedFn()
        case let .failed(status):
            hotkeyRecordingStatus = .blockingConflict(candidate: candidate, conflict: .registrationFailed(osStatus: status))
        case .registered:
            guard canRecord(candidate) else { return }
            hotkeyBinding = candidate
            endRecording()
            hotkeyRegistered = true
            hotkeyConflict = warning
            persistSettings()
            clearUnboundError()
        }
    }

    public func retryHotkeyRecording() {
        guard isRecordingHotkey else { return }
        hotkeyRecordingStatus = .listening(liveModifierSymbols: [])
    }

    private func endRecording() {
        hotkeyRecordingStatus = .idle
        suspendedHotkeyForRecording = false
    }

    public func cancelHotkeyRecording() {
        guard isRecordingHotkey else { return }
        let restore = suspendedHotkeyForRecording
        endRecording()
        if restore { registerCurrentHotkey(reportFailure: false) }
    }

    public func refreshHotkeyConflicts() {
        if hotkeyRegistered {
            hotkeyConflict = hotkeyConflictChecker.checkConflict(for: hotkeyBinding)
        }
    }

    public func recheckAndRebindHotkey() {
        refreshFnPermission()
        if hotkeyRegistered {
            refreshHotkeyConflicts()
        } else if !hotkeyBinding.isFnKey {
            registerCurrentHotkey()
        }
    }

    @discardableResult
    public func saveAPIKey(_ rawKey: String, enabling requestedModel: TranslationModel = .livePrompt) -> Bool {
        let trimmed = rawKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            lastErrorMessage = "请输入有效的 Gemini API 密钥。"
            return false
        }
        do {
            try keychainStore.saveAPIKey(trimmed)
            guard keychainStore.hasAPIKey() else {
                lastErrorMessage = "无法确认钥匙串中的密钥，请重试。"
                return false
            }
            hasAPIKey = true
            if enabledModels.isEmpty {
                setModelEnabled(requestedModel, enabled: true)
            }
            voicePage.refresh(self)
            lastErrorMessage = nil
            lastNoticeMessage = "Gemini API 密钥已安全保存至系统钥匙串。"
            return true
        } catch {
            lastErrorMessage = "保存密钥至钥匙串失败，请稍后重试。"
            return false
        }
    }

    public func deleteAPIKey() {
        do {
            try keychainStore.deleteAPIKey()
            if !keychainStore.hasAPIKey() {
                if isSessionRunning { stopSession() }
                clearModels()
            }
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

    public func requestStartOrRouteToSetup() -> SettingsSection? {
        refreshPermissionStatus()
        if !hotkeyRegistered {
            registerCurrentHotkey(reportFailure: false)
        }
        if let section = firstMissingPrerequisiteSection {
            return section
        }
        startSession()
        if !isSessionRunning && !hasAPIKey {
            return .apiKey
        }
        return nil
    }

    public func restartSessionIfRunning() {
        guard isSessionRunning else { return }
        if isPTTPressed {
            lastNoticeMessage = nil
            lastErrorMessage = Self.holdRestartBlockedMessage
            return
        }
        stopSession()
        startSession()
    }

    public func startSession() {
        refreshPermissionStatus()
        guard microphonePermission == .authorized else {
            lastErrorMessage = "尚未授予麦克风权限，请前往「音频」开启麦克风访问。"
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
                clearModels()
                lastErrorMessage = SessionFailureMapper.chineseMessage(forSafeCode: "missing_api_key")
                return
            }
            if !hasAPIKey { restoreModels(settingsStore.load()) }
            apiKey = loaded
            hasAPIKey = true
        } catch {
            lastErrorMessage = "读取系统钥匙串中的 Gemini API 密钥失败。"
            return
        }

        if activeSession != nil {
            stopSession()
        }

        clearCaptionLinger()
        lastErrorMessage = nil
        lastNoticeMessage = nil
        connectionDegradedMessage = nil
        activeRouteSummary = nil
        activeAECStatus = nil
        turnsCompleted = 0
        isPTTPressed = false
        transcript = TranscriptState()

        var configuration = EngineSessionConfiguration(
            apiKey: apiKey,
            targetLang: targetLanguage,
            inputDevice: selectedInputDeviceName,
            monitorSpeakers: monitorSpeakers,
            pipeline: defaultModel
        )
        switch defaultModel {
        case .livePrompt, .liveTranslate: configuration.voice = geminiVoice
        case nil: configuration.voice = nil
        }

        do {
            let handle = try engineClient.startSession(configuration: configuration) { [weak self] sessionID, notification in
                Task { @MainActor [weak self] in
                    self?.handleSessionNotification(sessionID: sessionID, notification: notification)
                }
            }
            activeSession = handle
            activeSessionID = handle.sessionID
            activeSessionAudioConfig = ActiveSessionAudioConfig(
                inputDevice: selectedInputDeviceName,
                monitorSpeakers: monitorSpeakers
            )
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
        guard !isRecordingHotkey, isSessionRunning, let session = activeSession, !isPTTPressed else { return }
        voicePage.stop()
        isPTTPressed = true
        beginCaptionLingerHold()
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
            return
        }
        if transportState == .ready || transportState == .passthroughIdle {
            scheduleCaptionLingerDecayIfNeeded()
        }
    }

    public func handleSystemSafetyEvent(_ event: SystemSafetyEvent) {
        voicePage.stop()
        if event == .appWillTerminate {
            endRecording()
            registrationID = UUID()
        } else {
            cancelHotkeyRecording()
        }
        let wasPressed = isPTTPressed
        isPTTPressed = false
        clearCaptionLinger()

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

    private func beginCaptionLingerHold() {
        lingerTimerScheduler.cancel()
        isCaptionLingering = true
    }

    private func scheduleCaptionLingerDecayIfNeeded() {
        guard isSessionRunning,
              !isPTTPressed,
              !transportState.isLiveSpeaking,
              isCaptionLingering
        else {
            return
        }
        guard transcript.hasContent else {
            clearCaptionLinger()
            return
        }
        lingerTimerScheduler.schedule(after: captionLingerDuration) { [weak self] in
            self?.isCaptionLingering = false
        }
    }

    private func clearCaptionLinger() {
        lingerTimerScheduler.cancel()
        isCaptionLingering = false
    }

    private func persistSettings() {
        var settings = PersistedSettings(
            targetLanguage: targetLanguage,
            selectedInputDeviceName: selectedInputDeviceName,
            monitorSpeakers: monitorSpeakers,
            hotkeyBinding: hotkeyBinding,
            hideHUDWhenIdle: hideHUDWhenIdle,
            enabledModels: enabledModels,
            defaultModel: defaultModel
        )
        settings.geminiVoice = geminiVoice
        settingsStore.save(settings)
    }

    private func registerCurrentHotkey(reportFailure: Bool = true) {
        guard !suspendedHotkeyForRecording else { return }
        switch register(hotkeyBinding) {
        case .registered:
            hotkeyRegistered = true
            clearUnboundError()
        case .permissionRequired:
            fnAuthorized = false
            hotkeyRegistered = false
            hotkeyConflict = .permissionRequired
            return
        case let .failed(status):
            hotkeyRegistered = false
            hotkeyConflict = .registrationFailed(osStatus: status)
        }
        if !hotkeyRegistered {
            if activeSession != nil { stopSession() }
            if reportFailure {
                lastErrorMessage = SessionFailureMapper.chineseMessage(forSafeCode: "hotkey_unbound")
            }
        }
        refreshHotkeyConflicts()
    }

    private func clearUnboundError() {
        if lastErrorMessage == SessionFailureMapper.chineseMessage(forSafeCode: "hotkey_unbound") {
            lastErrorMessage = nil
        }
    }

    private func register(_ binding: HotkeyBinding) -> HotkeyRegistrationResult {
        // A Carbon callback can still be queued on the main thread after unregistering.
        let id = UUID()
        registrationID = id
        return hotkeyController.register(
            binding: binding,
            onPressed: { [weak self] in
                guard self?.registrationID == id else { return }
                self?.handleHotkeyPressed()
            },
            onReleased: { [weak self] in
                guard self?.registrationID == id else { return }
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
        clearCaptionLinger()
        activeSession = nil
        activeSessionID = nil
        activeSessionAudioConfig = nil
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
                clearCaptionLinger()
            } else if state.isLiveSpeaking {
                beginCaptionLingerHold()
            } else if state == .ready || state == .passthroughIdle {
                scheduleCaptionLingerDecayIfNeeded()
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
            if isSessionRunning && transcript.hasContent {
                beginCaptionLingerHold()
                if !isPTTPressed && (transportState == .ready || transportState == .passthroughIdle) {
                    scheduleCaptionLingerDecayIfNeeded()
                }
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
