import AppKit
import Darwin
import Foundation
import Observation

public struct ConfirmedSession: Equatable, Sendable {
    public var targetLanguage: String
    public let configuration: ConfirmedConfiguration?
}

@MainActor
@Observable
public final class AppModel: CustomDebugStringConvertible {
    public nonisolated var debugDescription: String { "AppModel(<redacted>)" }

    private struct LaunchSelection: Equatable {
        let pipeline: TranslationModel?
        var targetLanguage: String
        let voiceSource: VoiceSourceSelection
        let personalVoiceTier: PersonalVoiceStepTier
        let inputTag: String
        let monitorSpeakers: Bool
    }

    private enum SessionPhase {
        case stopped
        case waiting(UUID)
        case connecting(LaunchSelection)
        case running(LaunchSelection, ConfirmedSession, pendingLanguage: String?)

        var launch: LaunchSelection? {
            switch self {
            case .stopped, .waiting: nil
            case let .connecting(selection), let .running(selection, _, _): selection
            }
        }
    }

    public static let defaultCaptionLingerDuration: TimeInterval = 6.0

    var meetingPromptEnabled: Bool {
        didSet {
            if !meetingPromptEnabled { pendingMeeting = nil }
            if oldValue != meetingPromptEnabled { onMeetingPromptEnabledChange?(meetingPromptEnabled) }
            persistSettings()
        }
    }

    @ObservationIgnored var onMeetingPromptEnabledChange: ((Bool) -> Void)?
    @ObservationIgnored var onMeetingPromptChange: ((UInt64?) -> Void)?
    @ObservationIgnored private var lastMeetingEntry: UInt64?
    @ObservationIgnored private var meetingBlocks: Set<SystemSafetyEvent> = []
    private enum HotkeyState {
        case released, held, awaitingRelease
    }

    private var hotkeyState: HotkeyState = .released
    @ObservationIgnored private var pendingMeeting: UInt64? {
        didSet {
            if oldValue != pendingMeeting { onMeetingPromptChange?(pendingMeeting) }
        }
    }

    func handleMeetingEvent(_ event: MeetingEvent) {
        switch event {
        case let .entered(id):
            if let lastMeetingEntry, id <= lastMeetingEntry { return }
            lastMeetingEntry = id
            pendingMeeting = meetingPromptEnabled && meetingBlocks.isEmpty && !isSessionRunning ? id : nil
        case let .left(id):
            ignoreMeeting(id)
        }
    }

    func ignoreMeeting(_ id: UInt64) {
        if pendingMeeting == id { pendingMeeting = nil }
    }

    func confirmMeeting(_ id: UInt64) -> SettingsSection? {
        guard pendingMeeting == id, !isSessionRunning else { return nil }
        pendingMeeting = nil
        guard !isRecordingHotkey else { return .general }
        refreshFnPermission()
        if hotkeyState == .held { hotkeyState = .awaitingRelease }
        return requestStartOrRouteToSetup()
    }

    public var selectedSection: SettingsSection = .general {
        didSet {
            if oldValue != selectedSection {
                voicePage.refresh(self)
                cancelHotkeyRecording()
            }
        }
    }

    private var globalTargetLanguage: String
    public var targetLanguage: String { activeMeeting?.targetLanguage ?? globalTargetLanguage }
    public private(set) var inputDeviceSelection: InputDeviceSelection
    public var selectedInputDeviceName: String? { inputDeviceSelection.name }
    private var explicitInputName: String?
    public private(set) var allowOfflinePassthrough: Bool
    private var suppressInterruptedCaptions = false
    private var interruptedHold = false

    public func setAllowOfflinePassthrough(_ enabled: Bool) {
        guard !isSessionRunning, !isPTTPressed else { return }
        allowOfflinePassthrough = enabled
        persistSettings()
    }

    public var needsFreshPress: Bool {
        interruptedHold && isPTTPressed && transportState != .offlineMuted
    }

    var mutePrompt: String? {
        if transportState == .offlineMuted { return "已静音，等待重连" }
        if needsFreshPress { return "已静音，请松开后再按" }
        if transportState == .passthroughIdle && isPTTPressed { return "正在等待原声直通确认" }
        return nil
    }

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
    public private(set) var backupModel: TranslationModel?
    public private(set) var defaultModel: TranslationModel?

    public private(set) var hasAPIKey: Bool = false
    public private(set) var microphonePermission: MicrophoneAuthorizationState = .notDetermined

    public private(set) var deviceSnapshot: FfiDeviceSnapshot? = nil
    public private(set) var isRefreshingDevices: Bool = false

    public private(set) var transportState: TransportState = .disconnected
    public private(set) var statusLabel: String = TransportState.disconnected.canonicalLabel
    private var phase = SessionPhase.stopped
    private var retryCount = 0
    private var activeMeeting: MeetingPreference?
    public var confirmedSession: ConfirmedSession? {
        guard case let .running(_, confirmed, _) = phase else { return nil }
        return confirmed
    }
    private var selection: LaunchSelection {
        LaunchSelection(
            pipeline: defaultModel, targetLanguage: globalTargetLanguage,
            voiceSource: selectedVoiceSource, personalVoiceTier: personalVoiceTier,
            inputTag: inputDeviceSelection.tag, monitorSpeakers: monitorSpeakers
        )
    }
    public var needsSessionRestart: Bool {
        guard let launch = phase.launch else { return false }
        return launch != selection
    }
    public var hudLanguage: String? { confirmedSession?.targetLanguage }
    public var isSessionRunning: Bool {
        if case .stopped = phase { return false }
        return true
    }
    var hotkeyHeld: Bool { isHotkeyHeld }
    public private(set) var isHotkeyHeld = false
    private(set) var deviceAvailable = true
    private var interruptionReason: DeviceReason?
    var deviceMessage: String? {
        guard let interruptionReason else { return nil }
        let cause: String
        switch interruptionReason {
        case .inputLost: cause = "输入设备断开"
        case .defaultChanged: cause = "默认输入已更改"
        case .loopback: cause = "检测到回环输入"
        case .writerLost: cause = "虚拟麦克风中断"
        case .restored: return nil
        }
        guard deviceAvailable else { return "\(cause)，已静音" }
        let action = isHotkeyHeld ? "松开后重按" : "可重新发言"
        return "\(cause) · 已恢复，\(action)"
    }

    private var pressInterrupted = false
    private var sentHotkeyDown = false
    private var refreshPending = false
    public var isPTTPressed: Bool { sentHotkeyDown && !pressInterrupted }
    public private(set) var activeRouteSummary: String? = nil
    public private(set) var activeAECStatus: String? = nil
    public private(set) var turnsCompleted: Int = 0
    public private(set) var transcript: TranscriptState = TranscriptState()
    public private(set) var connectionDegradedMessage: String? = nil
    private var appError: String?
    public private(set) var lastErrorMessage: String? {
        get { appError ?? deviceRefreshError }
        set {
            appError = newValue
            deviceRefreshError = nil
        }
    }
    private var generalNotice: String?
    public private(set) var lastNoticeMessage: String? {
        get { deviceMessage ?? generalNotice }
        set { generalNotice = newValue }
    }

    private var deviceRefreshError: String?

    @ObservationIgnored private let settingsStore: any SettingsStoring
    @ObservationIgnored private let keychainStore: any KeychainStoring
    @ObservationIgnored private let microphonePermissionProvider: any MicrophonePermissionProviding
    @ObservationIgnored private let modifierPermissionProvider: any ModifierMonitoringPermissionProviding
    @ObservationIgnored private let hotkeyConflictChecker: any HotkeyConflictChecking
    @ObservationIgnored private var suspendedHotkeyForRecording = false
    @ObservationIgnored private var registrationID = UUID() {
        didSet { hotkeyState = .released }
    }
    @ObservationIgnored private let hotkeyController: any HotkeyControlling
    @ObservationIgnored private let engineClient: any EngineClientControlling
    @ObservationIgnored private var fnCheckID: UUID?
    @ObservationIgnored private let fnCheckScheduler: any LingerTimerScheduling
    @ObservationIgnored private let lingerTimerScheduler: any LingerTimerScheduling
    @ObservationIgnored private let captionLingerDuration: TimeInterval
    @ObservationIgnored private let liveLanguageEnabled: Bool
    @ObservationIgnored private let languageTimer: any LingerTimerScheduling
    @ObservationIgnored private let languageNow: @MainActor () -> TimeInterval
    private var supportsLiveLanguage = false
    private var languageRequestID: UInt64 = 0
    private var pendingLanguage: (id: UInt64, target: String, deadline: TimeInterval)?
    private var ignoredThroughTurn: UInt64?

    @ObservationIgnored private var activeSession: (any EngineSessionHandling)?
    @ObservationIgnored private let recoveryTimerScheduler: any LingerTimerScheduling

    private static let holdLanguageChangeBlockedMessage = "按住说话期间无法切换目标语言，请先松开快捷键后再切换。"
    private static let holdRestartBlockedMessage = "按住说话期间无法重启会话，请先松开快捷键后再试。"

    public var targetLanguageBinding: String {
        get { targetLanguage }
        set { setTargetLanguage(newValue) }
    }

    public var selectedInputDeviceSelection: String {
        get { inputDeviceSelection.tag }
        set {
            if newValue.isEmpty {
                selectMicrophone(uid: nil)
            } else if let mic = physicalMics.first(where: { InputDeviceSelection.tag(for: $0.uid) == newValue }) {
                selectMicrophone(uid: mic.uid)
            }
        }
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
        guard let active = phase.launch else { return false }
        return active.inputTag != inputDeviceSelection.tag || active.monitorSpeakers != monitorSpeakers
    }

    public var hudPresentationMode: HUDPresentationMode {
        guard isSessionRunning, transportState.isSessionActive else {
            return .hidden
        }
        if deviceMessage != nil || needsFreshPress || transportState == .offlineMuted || transportState == .passthroughIdle {
            return .compactPill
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
        missingPrerequisites.isEmpty && microphoneAvailable
    }

    public convenience init(
        settingsStore: any SettingsStoring = UserDefaultsSettingsStore(),
        keychainStore: any KeychainStoring = SystemKeychainStore(),
        microphonePermissionProvider: any MicrophonePermissionProviding = SystemMicrophonePermissionProvider(),
        hotkeyController: any HotkeyControlling = CarbonHotkeyController(),
        hotkeyConflictChecker: any HotkeyConflictChecking = SystemHotkeyConflictChecker(),
        modifierPermissionProvider: any ModifierMonitoringPermissionProviding = SystemModifierMonitoringPermissionProvider(),
        engineClient: any EngineClientControlling = ProcessEngineClient(),
        recoveryTimerScheduler: any LingerTimerScheduling = MainQueueLingerTimerScheduler(),
        lingerTimerScheduler: any LingerTimerScheduling = MainQueueLingerTimerScheduler(),
        fnCheckScheduler: any LingerTimerScheduling = MainQueueLingerTimerScheduler(),
        captionLingerDuration: TimeInterval = AppModel.defaultCaptionLingerDuration,
        liveLanguageEnabled: Bool = false,
        languageTimer: any LingerTimerScheduling = MainQueueLingerTimerScheduler(),
        languageNow: @escaping @MainActor () -> TimeInterval = { ProcessInfo.processInfo.systemUptime },
        profileKeyStore: any ProfileKeyStoring = SystemProfileKeyStore(),
        personalVoiceClient: PersonalVoiceClient? = nil
    ) {
        self.init(
            settingsStore: settingsStore,
            keychainStore: keychainStore,
            microphonePermissionProvider: microphonePermissionProvider,
            hotkeyController: hotkeyController,
            hotkeyConflictChecker: hotkeyConflictChecker,
            modifierPermissionProvider: modifierPermissionProvider,
            engineClient: engineClient,
            recoveryTimerScheduler: recoveryTimerScheduler,
            lingerTimerScheduler: lingerTimerScheduler,
            fnCheckScheduler: fnCheckScheduler,
            captionLingerDuration: captionLingerDuration,
            liveLanguageEnabled: liveLanguageEnabled,
            languageTimer: languageTimer,
            languageNow: languageNow,
            profileKeyStore: profileKeyStore,
            personalVoiceClient: personalVoiceClient,
            personalVoicePlayer: PhysicalPreviewPlayer(), personalVoiceRecorder: PersonalVoiceRecorder()
        )
    }

    init(
        settingsStore: any SettingsStoring = UserDefaultsSettingsStore(),
        keychainStore: any KeychainStoring = SystemKeychainStore(),
        microphonePermissionProvider: any MicrophonePermissionProviding = SystemMicrophonePermissionProvider(),
        hotkeyController: any HotkeyControlling = CarbonHotkeyController(),
        hotkeyConflictChecker: any HotkeyConflictChecking = SystemHotkeyConflictChecker(),
        modifierPermissionProvider: any ModifierMonitoringPermissionProviding = SystemModifierMonitoringPermissionProvider(),
        engineClient: any EngineClientControlling = ProcessEngineClient(),
        recoveryTimerScheduler: any LingerTimerScheduling = MainQueueLingerTimerScheduler(),
        lingerTimerScheduler: any LingerTimerScheduling = MainQueueLingerTimerScheduler(),
        fnCheckScheduler: any LingerTimerScheduling = MainQueueLingerTimerScheduler(),
        captionLingerDuration: TimeInterval = AppModel.defaultCaptionLingerDuration,
        liveLanguageEnabled: Bool = false,
        languageTimer: any LingerTimerScheduling = MainQueueLingerTimerScheduler(),
        languageNow: @escaping @MainActor () -> TimeInterval = { ProcessInfo.processInfo.systemUptime },
        profileKeyStore: any ProfileKeyStoring = SystemProfileKeyStore(),
        personalVoiceClient: PersonalVoiceClient? = nil,
        personalVoicePlayer: PhysicalPreviewPlayer = PhysicalPreviewPlayer(),
        personalVoiceRecorder: PersonalVoiceRecorder = PersonalVoiceRecorder()
    ) {
        self.personalVoicePlayer = personalVoicePlayer
        self.personalVoiceRecorder = personalVoiceRecorder
        self.profileKeyStore = profileKeyStore
        let resolvedVoiceClient = personalVoiceClient ?? PersonalVoiceClient(engine: engineClient, keys: profileKeyStore)
        self.personalVoiceClient = resolvedVoiceClient
        self.xvcInstaller = XvcRuntimeInstaller(
            installRoot: resolvedVoiceClient.profileRoot
                .deletingLastPathComponent()
                .appendingPathComponent("xvc"),
            verifyRuntime: { dir in try await resolvedVoiceClient.checkRuntime(at: dir.path) }
        )
        self.settingsStore = settingsStore
        self.keychainStore = keychainStore
        self.microphonePermissionProvider = microphonePermissionProvider
        self.modifierPermissionProvider = modifierPermissionProvider
        self.hotkeyController = hotkeyController
        self.hotkeyConflictChecker = hotkeyConflictChecker
        self.engineClient = engineClient
        self.fnCheckScheduler = fnCheckScheduler
        self.recoveryTimerScheduler = recoveryTimerScheduler
        self.lingerTimerScheduler = lingerTimerScheduler
        self.captionLingerDuration = captionLingerDuration
        self.liveLanguageEnabled = liveLanguageEnabled
        self.languageTimer = languageTimer
        self.languageNow = languageNow

        let persisted = settingsStore.load()
        geminiVoice = persisted.geminiVoice
        selectedVoiceSource = persisted.selectedVoiceSource
        personalVoiceProfileID = persisted.personalVoiceProfileID
        personalVoiceProfileVersion = persisted.personalVoiceProfileVersion
        personalVoiceTier = persisted.personalVoiceTier
        meetingPreferences = persisted.meetingPreferences
        globalTargetLanguage = LanguageCatalog.normalize(persisted.targetLanguage) ?? LanguageCatalog.defaultCode
        self.inputDeviceSelection = persisted.inputDeviceSelection
        self.allowOfflinePassthrough = persisted.allowOfflinePassthrough
        self.monitorSpeakers = persisted.monitorSpeakers
        self.hotkeyBinding = persisted.hotkeyBinding
        self.fnAuthorized = modifierPermissionProvider.isAuthorized()
        self.hideHUDWhenIdle = persisted.hideHUDWhenIdle
        self.meetingPromptEnabled = persisted.meetingPromptEnabled
        personalVoice.cachedDownloadBytes = xvcInstaller.cachedBytes()

        self.hasAPIKey = keychainStore.hasAPIKey()
        self.microphonePermission = microphonePermissionProvider.authorizationState()
        self.transportState = .disconnected
        self.statusLabel = TransportState.disconnected.canonicalLabel

        if hasAPIKey {
            restoreModels(persisted)
        } else if persisted.backupModel != nil {
            var sanitized = persisted
            sanitized.backupModel = nil
            settingsStore.save(sanitized)
        }
        restoreVoiceStatus()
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
        if let backup = settings.backupModel, enabledModels.contains(backup), backup != defaultModel {
            backupModel = backup
        }
    }

    private(set) var meetingPreferences: [String: MeetingPreference] = [:]
    private(set) var pendingMeetingAppID: String? {
        didSet {
            if oldValue != pendingMeetingAppID { interaction = UUID() }
        }
    }

    @discardableResult
    func saveMeetingPreference(bundleID: String, language: String, voice: GeminiVoice?) -> Bool {
        guard let id = MeetingPreference.canonicalID(bundleID),
              let code = LanguageCatalog.normalize(language) else { return false }
        meetingPreferences[id] = MeetingPreference(targetLanguage: code, voiceName: voice?.name)
        if pendingMeetingAppID == id { pendingMeetingAppID = nil }
        persistMeetingPreferences()
        return true
    }

    func removeMeetingPreference(bundleID: String) {
        guard let id = MeetingPreference.canonicalID(bundleID) else { return }
        meetingPreferences.removeValue(forKey: id)
        if pendingMeetingAppID == id { pendingMeetingAppID = nil }
        persistMeetingPreferences()
    }

    func clearMeetingPreferences() {
        meetingPreferences.removeAll()
        pendingMeetingAppID = nil
        persistMeetingPreferences()
    }

    private func persistMeetingPreferences() {
        if let store = settingsStore as? any MeetingPreferenceStoring {
            store.saveMeetingPreferences(meetingPreferences)
            return
        }
        var settings = settingsStore.load()
        settings.meetingPreferences = meetingPreferences
        settingsStore.save(settings)
    }

    func selectMeetingApps(_ ids: [String]) {
        guard !isSessionRunning, !isPTTPressed else { return }
        pendingMeetingAppID = nil
        guard let first = ids.first, let id = MeetingPreference.canonicalID(first),
              meetingPreferences[id] != nil,
              ids.dropFirst().allSatisfy({ MeetingPreference.canonicalID($0) == id }) else { return }
        pendingMeetingAppID = id
    }

    private func resolveVoice(_ meeting: MeetingPreference?) -> VoiceUse {
        let available: [VoiceEntry]?
        switch voicePage.state {
        case .loaded(let entries): available = entries
        case .empty: available = []
        default: available = nil
        }
        return VoiceResolver.resolve(source: selectedVoiceSource, tier: personalVoiceTier,
            model: defaultModel, backup: backupModel, meeting: meeting, available: available)
    }

    func profileName(_ id: String) -> String {
        personalVoice.snapshot?.rows.first { $0.id == id }?.name ?? "我的音色"
    }

    var globalVoiceTitle: String {
        switch selectedVoiceSource {
        case .defaultVoice: "默认音色"
        case .gemini(let voice): "Gemini 预设 · " + voice.name
        case .personal(let id, _): "个人音色 · " + profileName(id)
        }
    }

    var effectiveVoiceName: String {
        let resolved = nextVoice
        if let id = resolved.id { return profileName(id) }
        if let preset = resolved.preset { return preset.name }
        return "默认音色"
    }

    var effectiveVoiceSourceLabel: String {
        let resolved = nextVoice
        if resolved.id != nil { return "个人音色" }
        if resolved.preset != nil { return "Gemini 预设" }
        return "默认"
    }

    var effectiveModelSummary: String {
        let resolved = nextVoice
        let modelName = resolved.model?.title ?? "未配置"
        if let step = resolved.step {
            let tierLabel = PersonalVoiceStepTier(rawValue: step)?.label ?? "\(step) ms"
            return "\(modelName)（暂停备用模型）· \(tierLabel)"
        }
        return modelName
    }

    var activeSessionModelTitle: String {
        if let session = confirmedSession {
            return session.configuration?.pipeline.title ?? "配置未知"
        }
        if activeProfileID != nil {
            return TranslationModel.livePrompt.title
        }
        return (phase.launch?.pipeline ?? defaultModel)?.title ?? "未配置"
    }

    var defaultXvcRuntimeDir: String {
        personalVoice.runtime?.expectedDir
            ?? PersonalVoiceClient.defaultProfileRoot
                .deletingLastPathComponent()
                .appendingPathComponent("xvc").path
    }

    var activePersonalVoiceSessionFault: PersonalVoiceFault? {
        if case .fault(let fault) = personalVoice.status { return fault }
        return nil
    }

    var effectiveXvcRuntimeFault: PersonalVoiceFault? {
        if let fault = personalVoice.runtimeFault { return fault }
        if case .fault(let fault) = personalVoice.status, case .runtimeMissing = fault.kind {
            return fault
        }
        return nil
    }

    private var sessionProvesRuntimeReady: Bool {
        switch personalVoice.status {
        case .ready:
            return true
        case .fault(let fault):
            if case .turnOverload = fault.kind { return true }
            return false
        case .idle, .selected, .preparing:
            return false
        }
    }

    var xvcRuntimeDisplayState: PersonalVoiceRuntimeDisplayState {
        let hasInstalledDir = personalVoice.installedDiskBytes != nil
        if let fault = effectiveXvcRuntimeFault {
            if fault.code == "runtime_unavailable" && !hasInstalledDir {
                return .notInstalled
            }
            return .verificationFailed
        }
        if personalVoice.runtime?.ready == true || sessionProvesRuntimeReady {
            return .ready
        }
        if let runtime = personalVoice.runtime {
            let code = runtime.errorCode ?? "runtime_unavailable"
            if code == "runtime_unavailable" && !hasInstalledDir {
                return .notInstalled
            }
            return .verificationFailed
        }
        return .unchecked
    }

    var isPersonalVoiceEngineReadyForTier: Bool {
        xvcRuntimeDisplayState == .ready
    }

    private var nextVoice: VoiceUse { resolveVoice(pendingMeetingAppID.flatMap { meetingPreferences[$0] }) }
    var nextVoiceTitle: String { voiceTitle(nextVoice.id, nextVoice.preset, nextVoice.model, nextVoice.step) }
    var preparingName: String? { confirmedSession == nil ? activeProfileID.map(profileName) : nil }
    var currentVoiceTitle: String? {
        guard let session = confirmedSession else { return nil }
        guard let c = session.configuration else { return "配置未知" }
        return voiceTitle(c.personalVoiceID, c.voice, c.pipeline, c.personalVoiceStepMs)
    }
    var showNextVoice: Bool {
        guard let c = confirmedSession?.configuration else { return pendingMeetingAppID != nil || confirmedSession != nil }
        let next = nextVoice
        return c.pipeline != next.model || c.personalVoiceID != next.id || c.voice != next.preset ||
            c.personalVoiceStepMs != next.step
    }
    private func voiceTitle(_ id: String?, _ preset: GeminiVoice?, _ model: TranslationModel?, _ step: UInt16?) -> String {
        let translation = model?.title ?? "未配置"
        if let id {
            let tier = step.map { "\($0) ms" } ?? "档位未知"
            return "个人音色 · \(profileName(id)) · \(translation) · \(tier)"
        }
        return (preset.map { "Gemini 预设 · " + $0.name } ?? "默认音色") + " · " + translation
    }

    public let personalVoice = PersonalVoiceState()
    private let profileKeyStore: any ProfileKeyStoring
    private let personalVoiceClient: PersonalVoiceClient
    public var xvcInstaller: XvcRuntimeInstaller
    @ObservationIgnored private var xvcInstallTask: Task<Void, Never>?
    @ObservationIgnored private var xvcInstallGeneration: UInt64 = 0
    var personalVoicePlayer: PhysicalPreviewPlayer
    var personalVoiceRecorder: PersonalVoiceRecorder
    public private(set) var selectedVoiceSource: VoiceSourceSelection = .defaultVoice
    public private(set) var personalVoiceProfileID: String?
    public private(set) var personalVoiceProfileVersion: UInt16?
    public private(set) var personalVoiceTier = PersonalVoiceStepTier.defaultTier
    public private(set) var isPreparingVoice = false
    @ObservationIgnored private var voiceRefreshID = UUID()
    @ObservationIgnored private var voiceOperations: [UUID: () -> Void] = [:]
    @ObservationIgnored private var extractionID: UUID?
    private var activeProfileID: String?
    var voicePage = VoicePageState()
    public private(set) var geminiVoice: GeminiVoice?

    var selectedGeminiVoiceForCheckmark: GeminiVoice? {
        guard case .gemini(let voice) = selectedVoiceSource else { return nil }
        return voice
    }

    private func restoreVoiceStatus() {
        if case .fault(let fault) = personalVoice.status, appError == fault.message { appError = nil }
        guard case .personal(let id, _) = selectedVoiceSource else {
            personalVoice.status = .idle
            return
        }
        if isPreparingVoice, activeProfileID == id {
            personalVoice.status = .preparing(stepMs: phase.launch?.personalVoiceTier.rawValue ?? personalVoiceTier.rawValue)
        } else if let config = confirmedSession?.configuration, config.personalVoiceID == id, let step = config.personalVoiceStepMs {
            personalVoice.status = .ready(profileID: id, stepMs: step)
        } else {
            personalVoice.status = .selected
        }
    }

    public func setVoice(_ voice: GeminiVoice?) {
        guard !voiceChangesBlocked else { return }
        geminiVoice = voice
        changeVoice(voice.map(VoiceSourceSelection.gemini) ?? .defaultVoice)
    }

    func selectDefaultVoice() {
        guard !voiceChangesBlocked else { return }
        changeVoice(.defaultVoice)
    }

    func fallbackToDefaultVoice() { selectDefaultVoice() }

    func selectPersonalVoice(profileID: String, version: UInt16) {
        guard !voiceChangesBlocked, VoiceSourceSelection.validID(profileID), version > 0 else { return }
        personalVoiceProfileID = profileID
        personalVoiceProfileVersion = version
        changeVoice(.personal(profileID: profileID, version: version))
    }

    private func changeVoice(_ source: VoiceSourceSelection) {
        stopAllVoicePreviews(reason: .voiceSwitch)
        interaction = UUID()
        selectedVoiceSource = source
        restoreVoiceStatus()
        persistSettings()
    }

    func setPersonalVoiceTier(_ tier: PersonalVoiceStepTier) {
        guard !voiceChangesBlocked else { return }
        if tier == .steady200, case .fault(let fault) = personalVoice.status,
           case .turnOverload = fault.kind { restoreVoiceStatus() }
        guard tier != personalVoiceTier else { return }
        stopAllVoicePreviews(reason: .voiceSwitch)
        personalVoiceTier = tier
        persistSettings()
    }

    func switchToSteadyTierAndRecover() {
        guard !voiceChangesBlocked else { return }
        setPersonalVoiceTier(.steady200)
        lastNoticeMessage = "200 ms 稳态档将在下次启动会话时生效。"
    }

    private func voiceFault(_ code: String, _ kind: PersonalVoiceFault.Kind, announce: Bool = true) {
        let message = SessionFailureMapper.chineseMessage(forSafeCode: code)
        personalVoice.status = .fault(.init(code: code, message: message, kind: kind))
        if announce { lastErrorMessage = message }
    }

    private func voiceCode(_ error: Error, fallback: String) -> String {
        if case EngineTransportError.personalVoiceFailed(let code) = error { return code }
        return fallback
    }

    private func voiceOperation<Result: Sendable>(
        id: UUID = UUID(), _ operation: @escaping @Sendable (PersonalVoiceClient) async throws -> Result
    ) async throws -> Result {
        try Task.checkCancellation()
        let task = Task { [personalVoiceClient] in
            try Task.checkCancellation()
            return try await operation(personalVoiceClient)
        }
        voiceOperations[id] = { task.cancel() }
        defer { voiceOperations[id] = nil }
        return try await withTaskCancellationHandler {
            let result = await task.result
            guard !task.isCancelled, !Task.isCancelled else { throw CancellationError() }
            return try result.get()
        } onCancel: { task.cancel() }
    }

    private var interaction = UUID()
    private var writing = false
    var voiceChangesBlocked: Bool { hotkeyState != .released || sentHotkeyDown || isHotkeyHeld }
    private var clearingXvcCache = false
    public var isXvcInstallerBusy: Bool { clearingXvcCache || personalVoice.installerStatus.isRunning }
    public var xvcLifecycleBlocked: Bool {
        if case .extracting = personalVoice.step { return true }
        if case .capturing = personalVoice.step { return true }
        return voiceAudioBusy || personalVoiceRecorder.isRecording || extractionID != nil
    }

    private func requireIdleXvcInstaller() -> Bool {
        guard isXvcInstallerBusy else { return true }
        lastErrorMessage = "本地 X-VC 组件正在处理中，请等待完成后再试。"
        return false
    }

    var voiceAudioBusy: Bool { isSessionRunning || isPreparingVoice || voiceChangesBlocked || isXvcInstallerBusy }

    func retryPersonalVoice(_ fault: PersonalVoiceFault) async {
        guard !voiceChangesBlocked, personalVoice.status == .fault(fault) || personalVoice.runtimeFault == fault else { return }
        restoreVoiceStatus()
        switch fault.kind {
        case .preparationFailed, .workerFailed, .turnOverload:
            if isSessionRunning { restartSessionIfRunning() } else { startSession() }
        case .profileError where fault.code == "invalid_key":
            startSession()
        default:
            await perform(.recheck)
        }
    }

    func deletionBlocked(_ id: String) -> Bool {
        voiceChangesBlocked || activeProfileID == id
    }

    private func forgetProfile(_ id: String) {
        guard personalVoiceProfileID == id else { return }
        personalVoiceProfileID = nil
        personalVoiceProfileVersion = nil
        if case .personal = selectedVoiceSource { changeVoice(.defaultVoice) }
        else { persistSettings() }
    }

    func togglePersonalVoicePreview(_ mode: PersonalVoicePreviewMode,
                                    sampleDirectory: () throws -> URL = PersonalVoiceClient.sampleDirectory) {
        let stopping = personalVoice.preview == mode && personalVoicePlayer.active
        stopAllVoicePreviews(reason: .voiceSwitch)
        guard !stopping, requireIdleXvcInstaller() else { return }
        guard !isSessionRunning, !isPreparingVoice, !voiceChangesBlocked else {
            voiceFault("session_active", .sessionActive)
            return
        }
        if case .converted(let id, _) = mode {
            guard let draft = personalVoice.draft, draft.target.id == id,
                  draft.editor == .compare || draft.editor == .new else { return }
        }
        personalVoice.preview = mode
        switch mode {
        case .original(let sample):
            do {
                let file = try sampleDirectory().appendingPathComponent(sample.rawValue + ".wav")
                personalVoicePlayer.play(data: try Data(contentsOf: file), isSessionRunning: isSessionRunning,
                                         isPTTPressed: isPTTPressed)
            } catch {
                personalVoice.preview = nil
                personalVoicePlayer.reportMissingSample()
            }
        case .converted(let id, let sample):
            guard let version = personalVoice.draft?.target.summary.formatVersion else { return }
            let step = personalVoiceTier.rawValue
            let taskID = "preview-\(UUID().uuidString.prefix(12))"
            personalVoicePlayer.playConverted(isSessionRunning: isSessionRunning, isPTTPressed: isPTTPressed) {
                [personalVoiceClient] in
                try await personalVoiceClient.renderPreview(taskID: taskID, sampleID: sample.rawValue,
                    profileID: id, profileVersion: version, stepMs: step)
            }
        }
    }

    func stopAllVoicePreviews(reason: PreviewStopReason = .pageExit) {
        voicePage.stop()
        personalVoicePlayer.stop()
        PreviewPlaybackCoordinator.shared.stop(reason)
        personalVoice.preview = nil
    }

    func loadVoices(using catalog: GeminiVoiceCatalog = GeminiVoiceCatalog()) async throws -> [VoiceEntry] {
        guard let key = try? keychainStore.loadAPIKey(),
              !key.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw VoiceCatalogError.missingKey
        }
        return try await catalog.fetch(key: key)
    }

    public func setBackupModel(_ model: TranslationModel?) {
        guard hasAPIKey, !isSessionRunning, !isPTTPressed, model != backupModel else { return }
        if let model, model == defaultModel || !enabledModels.contains(model) { return }
        backupModel = model
        persistSettings()
    }

    public func setDefaultModel(_ model: TranslationModel) {
        guard enabledModels.contains(model), model != defaultModel else { return }
        guard !hotkeyHeld else {
            lastNoticeMessage = nil
            lastErrorMessage = "请先松开说话快捷键，再切换翻译模型。"
            return
        }
        defaultModel = model
        if backupModel == model { backupModel = nil }
        voicePage.refresh(self)
        persistSettings()
        restartSessionIfRunning()
    }

    public func setModelEnabled(_ model: TranslationModel, enabled: Bool) {
        guard !isPTTPressed, hasAPIKey, enabledModels.contains(model) != enabled else { return }
        if enabled {
            enabledModels.insert(model)
            if defaultModel == nil { defaultModel = model }
        } else {
            guard model != defaultModel else {
                lastNoticeMessage = "请先将其他模型设为默认，再关闭此模型。"
                return
            }
            if backupModel == model {
                guard !isSessionRunning, !isPTTPressed else { return }
                backupModel = nil
            }
            enabledModels.remove(model)
        }
        persistSettings()
    }

    private func clearModels() {
        hasAPIKey = false
        enabledModels = []
        defaultModel = nil
        backupModel = nil
        voicePage.refresh(self)
        persistSettings()
    }

    public func setTargetLanguage(_ code: String) {
        guard let normalized = LanguageCatalog.normalize(code) else { return }
        guard normalized != globalTargetLanguage || activeMeeting != nil else { return }
        if hotkeyHeld {
            lastNoticeMessage = nil
            lastErrorMessage = Self.holdLanguageChangeBlockedMessage
            return
        }
        if supportsLiveLanguage, activeMeeting == nil, let session = activeSession {
            guard pendingLanguage == nil else { return }
            guard transportState == .ready else {
                lastErrorMessage = "会话尚未就绪，请等播报结束后再切换语言。"
                return
            }
            lastErrorMessage = nil
            lastNoticeMessage = nil
            languageRequestID += 1
            let id = languageRequestID
            pendingLanguage = (id, normalized, languageNow() + 15)
            scheduleLanguageTimeout(id: id, after: 15)
            do {
                try session.send(.setTargetLanguage(requestID: id, targetLang: normalized))
            } catch {
                stopUnconfirmedSwitch()
            }
            return
        }
        globalTargetLanguage = normalized
        persistSettings()

        if isSessionRunning {
            restartSessionIfRunning()
        } else if lastErrorMessage == Self.holdLanguageChangeBlockedMessage {
            lastErrorMessage = nil
        }
    }

    private func scheduleLanguageTimeout(id: UInt64, after delay: TimeInterval) {
        languageTimer.schedule(after: delay) { [weak self] in
            guard let self, let request = pendingLanguage, request.id == id else { return }
            let remaining = request.deadline - languageNow()
            if remaining > 0 {
                scheduleLanguageTimeout(id: id, after: remaining)
            } else {
                stopUnconfirmedSwitch()
            }
        }
    }

    private func stopUnconfirmedSwitch() {
        stopSession()
        lastErrorMessage = "无法确认目标语言，已停止会话并保留原语言。请重新启动会话。"
    }

    private func finishLanguageSwitch(id: UInt64, target: String, status: String, throughTurn: UInt64) {
        guard let request = pendingLanguage, request.id == id, request.target == target else { return }
        guard languageNow() < request.deadline else {
            stopUnconfirmedSwitch()
            return
        }
        languageTimer.cancel()
        pendingLanguage = nil
        switch status {
        case "ready":
            ignoredThroughTurn = max(ignoredThroughTurn ?? 0, throughTurn, transcript.turnGen)
            clearCaptionLinger()
            transcript = TranscriptState()
            guard case let .running(selection, current, _) = phase else { return }
            var launch = selection
            var confirmed = current
            launch.targetLanguage = target
            confirmed.targetLanguage = target
            phase = .running(launch, confirmed, pendingLanguage: nil)
            globalTargetLanguage = target
            persistSettings()
            lastErrorMessage = nil
        case "busy", "rejected":
            lastErrorMessage = "未能切换目标语言，已保留原语言。请在会话空闲时重试。"
        default:
            stopUnconfirmedSwitch()
        }
    }

    public func setSelectedInputDevice(_ deviceName: String?) {
        guard let name = deviceName, !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            saveMicrophone(.systemDefault)
            return
        }
        saveMicrophone(.legacy(name: name))
        if deviceSnapshot == nil {
            explicitInputName = name
        } else {
            reconcileMicrophone()
        }
    }

    func usableMicrophone(uid: String) -> FfiAudioDevice? {
        guard deviceSnapshot?.platform == .macOs,
              !uid.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        let matches = physicalMics.filter { $0.uid.utf8.elementsEqual(uid.utf8) }
        guard matches.count == 1, matches[0].uidReliable == true else { return nil }
        return matches[0]
    }

    var microphoneAvailable: Bool {
        switch inputDeviceSelection {
        case .systemDefault: true
        case let .fixed(uid, _): usableMicrophone(uid: uid) != nil
        case .legacy: explicitInputName != nil && deviceSnapshot == nil
        case .ambiguous: false
        }
    }

    public func selectMicrophone(uid: String?) {
        guard !isPTTPressed else { return }
        guard let uid else {
            saveMicrophone(.systemDefault)
            return
        }
        guard let mic = usableMicrophone(uid: uid) else { return }
        saveMicrophone(.fixed(uid: uid, name: mic.name))
    }

    private func saveMicrophone(_ selection: InputDeviceSelection) {
        guard selection != inputDeviceSelection else { return }
        explicitInputName = nil
        inputDeviceSelection = selection
        var settings = settingsStore.load()
        settings.inputDeviceSelection = selection
        settingsStore.save(settings)
    }

    private func reconcileMicrophone() {
        switch inputDeviceSelection {
        case let .legacy(name):
            let matches = physicalMics.filter { $0.name.utf8.elementsEqual(name.utf8) }
            if matches.count > 1 {
                saveMicrophone(.ambiguous(name: name))
            } else if let mic = matches.first {
                selectMicrophone(uid: mic.uid)
            }
        case let .fixed(uid, _):
            if let mic = usableMicrophone(uid: uid) {
                saveMicrophone(.fixed(uid: uid, name: mic.name))
            }
        case .systemDefault, .ambiguous:
            break
        }
    }

    public func setMonitorSpeakers(_ enabled: Bool) {
        guard !isPTTPressed else { return }
        monitorSpeakers = enabled
        persistSettings()
    }

    public func setHideHUDWhenIdle(_ hidden: Bool) {
        guard hideHUDWhenIdle != hidden else { return }
        hideHUDWhenIdle = hidden
        persistSettings()
    }

    private func syncFnCheck() {
        guard isSessionRunning, let sessionID = activeSession?.sessionID, hotkeyBinding.isFnKey, !isRecordingHotkey else {
            fnCheckID = nil
            fnCheckScheduler.cancel()
            return
        }
        guard fnCheckID == nil else { return }
        let id = UUID()
        fnCheckID = id
        fnCheckScheduler.schedule(after: 0.5) { [weak self] in
            guard let self, self.fnCheckID == id, self.activeSession?.sessionID == sessionID else { return }
            self.fnCheckID = nil
            self.refreshFnPermission()
            self.syncFnCheck()
        }
    }

    public func refreshFnPermission() {
        fnAuthorized = modifierPermissionProvider.isAuthorized()
        guard hotkeyBinding.isFnKey, !isRecordingHotkey else { return }
        if !fnAuthorized {
            if hotkeyRegistered {
                registrationID = UUID()
                hotkeyRegistered = false
                hotkeyController.unregister()
                if hotkeyHeld { handleHotkeyReleased() }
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
        if hotkeyHeld { handleHotkeyReleased() }
        hotkeyBinding = binding
        syncFnCheck()
        persistSettings()
        registerCurrentHotkey()
    }

    public func beginHotkeyRecording() {
        if hotkeyHeld { handleHotkeyReleased() }
        if !suspendedHotkeyForRecording {
            registrationID = UUID()
            hotkeyController.unregister()
            suspendedHotkeyForRecording = true
        }
        hotkeyRecordingStatus = .listening(liveModifierSymbols: [])
        syncFnCheck()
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
            syncFnCheck()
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
        syncFnCheck()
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
        defer {
            isRefreshingDevices = false
            if refreshPending {
                refreshPending = false
                Task { await refreshDevices() }
            }
        }

        do {
            let snapshot = try await engineClient.queryDevices()
            deviceSnapshot = snapshot
            reconcileMicrophone()
            deviceRefreshError = nil
        } catch let error as EngineTransportError {
            switch error {
            case .executableNotFound:
                deviceRefreshError = SessionFailureMapper.chineseMessage(forSafeCode: "engine_not_found")
            case let .deviceQueryFailed(code):
                deviceRefreshError = SessionFailureMapper.chineseMessage(forSafeCode: code)
            default:
                deviceRefreshError = "刷新音频设备状态失败，请确认 sonlo-engine 可用后重试。"
            }
        } catch {
            deviceRefreshError = "刷新音频设备状态失败，请稍后重试。"
        }
    }

    public func requestStartOrRouteToSetup() -> SettingsSection? {
        pendingMeeting = nil
        refreshPermissionStatus()
        if !hotkeyRegistered {
            registerCurrentHotkey(reportFailure: false)
        }
        if let section = firstMissingPrerequisiteSection {
            pendingMeetingAppID = nil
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
        if voiceChangesBlocked {
            lastNoticeMessage = nil
            lastErrorMessage = Self.holdRestartBlockedMessage
            return
        }
        guard activeSession != nil else { return }
        stopSession()
        startSession()
    }

    public func startSession() {
        guard !isSessionRunning else { return }
        pendingMeeting = nil
        let meeting = pendingMeetingAppID.flatMap { meetingPreferences[$0] }
        pendingMeetingAppID = nil
        retryCount = 0
        launchAttempt(meeting: meeting)
    }

    private func launchAttempt(meeting: MeetingPreference?) {
        guard microphoneAvailable else {
            lastErrorMessage = "所选麦克风不可用，请刷新设备列表或重新选择麦克风。"
            return
        }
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

        clearCaptionLinger()
        lastErrorMessage = nil
        lastNoticeMessage = nil
        connectionDegradedMessage = nil
        activeRouteSummary = nil
        activeAECStatus = nil
        turnsCompleted = 0
        transcript = TranscriptState()

        stopAllVoicePreviews(reason: .sessionStarted)
        cancelPersonalVoiceRecording()
        let launch = selection
        let route = resolveVoice(meeting)
        var personal: PersonalVoiceStartConfiguration?
        if let id = route.id, let version = route.version {
            guard !isXvcInstallerBusy else {
                lastErrorMessage = "本地 X-VC 组件正在安装或管理中，请等待完成或取消后再启动个人音色会话。"
                return
            }
            guard let key = try? profileKeyStore.loadProfileKey(), !key.isEmpty else {
                voiceFault("invalid_key", .profileError)
                return
            }
            personal = PersonalVoiceStartConfiguration(profileID: id, profileVersion: version,
                stepMs: launch.personalVoiceTier.rawValue, profileKeySecret: key,
                runtimeDir: personalVoice.runtime?.expectedDir, profileDir: personalVoiceClient.profileRoot.path)
        }
        var configuration = EngineSessionConfiguration(
            apiKey: apiKey,
            targetLang: meeting?.targetLanguage ?? launch.targetLanguage,
            inputDevice: explicitInputName,
            inputDeviceUID: inputDeviceSelection.uid,
            monitorSpeakers: launch.monitorSpeakers,
            pipeline: route.model,
            personalVoice: personal
        )
        configuration.allowOfflinePassthrough = allowOfflinePassthrough
        configuration.backupPipeline = route.backup
        configuration.voice = route.preset

        do {
            let handle = try engineClient.startSession(configuration: configuration) { [weak self] sessionID, notification in
                DispatchQueue.main.async { [weak self] in
                    self?.handleSessionNotification(sessionID: sessionID, notification: notification)
                }
            }
            activeSession = handle
            activeProfileID = personal?.profileID
            if let id = activeProfileID, personalVoice.snapshot == nil {
                Task { [weak self] in
                    guard let self, self.activeProfileID == id else { return }
                    await self.refreshProfiles(reconcile: false)
                }
            }
            activeMeeting = meeting
            phase = .connecting(launch)
            syncFnCheck()
            let id = handle.sessionID
            recoveryTimerScheduler.schedule(after: personal == nil ? 15 : 35) { [weak self] in
                guard let self, self.activeSession?.sessionID == id, case .connecting = self.phase else { return }
                if self.activeProfileID != nil {
                    self.voiceFault("timeout", .preparationFailed)
                    self.stopSession()
                } else {
                    self.recoverAfterInterruption(timedOut: true)
                }
            }
            transportState = .connecting
            statusLabel = retryCount == 0 ? TransportState.connecting.canonicalLabel : "正在恢复翻译会话…"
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

    enum DiagnosticExport: Equatable {
        case choosing, writing, finished(DiagnosticSaveResult)
    }

    private(set) var diagnosticExport: DiagnosticExport = .finished(.cancelled)

    var canExportDiagnostics: Bool {
        guard case .finished = diagnosticExport else { return false }
        return !hotkeyHeld
    }

    func beginDiagnosticExport() -> Bool {
        guard canExportDiagnostics else { return false }
        diagnosticExport = .choosing
        return true
    }

    @discardableResult
    func finishDiagnosticPanel(to url: URL?) -> Task<Void, Never>? {
        guard diagnosticExport == .choosing else { return nil }
        guard let url else {
            diagnosticExport = .finished(.cancelled)
            return nil
        }
        guard let diagnostics = (engineClient as? ProcessEngineClient)?.diagnostics else {
            diagnosticExport = .finished(.failed)
            return nil
        }
        diagnosticExport = .writing
        return Task {
            let result = await Task.detached { diagnostics.save(to: url) }.value
            diagnosticExport = .finished(result)
        }
    }

    public func stopSession() {
        interaction = UUID()
        guard let session = activeSession else {
            resetSessionState()
            return
        }
        closeSession(session, command: sentHotkeyDown ? .lock : .stop)
    }

    public func toggleSession() {
        if isSessionRunning {
            stopSession()
        } else {
            startSession()
        }
    }

    public func handleHotkeyPressed() {
        interaction = UUID()
        if personalVoiceRecorder.isRecording || extractionID != nil { cancelPersonalVoiceRecording() }
        if case .awaitingCatalog = personalVoice.step { cancelPersonalVoiceRecording() }
        if case .extracting = personalVoice.step { cancelPersonalVoiceRecording() }
        stopAllVoicePreviews(reason: .ptt)
        if isPreparingVoice || (activeProfileID != nil && confirmedSession == nil) {
            hotkeyState = .awaitingRelease
            return
        }
        guard hotkeyState != .awaitingRelease else { return }
        hotkeyState = .held
        guard !isRecordingHotkey, isSessionRunning, !hotkeyHeld, pendingLanguage == nil else { return }
        isHotkeyHeld = true
        guard let session = activeSession, deviceAvailable else { return }
        if case .connecting = phase, retryCount > 0 { return }
        let down = PttTiming.down(flag: PttTiming.flag) { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) }
        pressInterrupted = false
        interruptionReason = nil
        interruptedHold = transportState == .offlineMuted
        beginCaptionLingerHold()
        do {
            try session.send(down)
            sentHotkeyDown = true
        } catch {
            closeSession(session, command: .stop)
            lastErrorMessage = "发送按住说话指令失败，已自动停止会话。"
        }
    }

    public func handleHotkeyReleased() {
        hotkeyState = .released
        isHotkeyHeld = false
        interruptedHold = false
        guard sentHotkeyDown else { return }
        sentHotkeyDown = false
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

    private func resumeAfterSafetyEvent(_ block: SystemSafetyEvent) {
        guard meetingBlocks.remove(block) != nil, meetingBlocks.isEmpty,
              !isSessionRunning, hotkeyRegistered, hotkeyState != .released else { return }
        registerCurrentHotkey(reportFailure: false)
    }

    public func handleSystemSafetyEvent(_ event: SystemSafetyEvent) {
        switch event {
        case .screenUnlocked:
            resumeAfterSafetyEvent(.screenLocked)
            return
        case .systemWake:
            resumeAfterSafetyEvent(.systemSleep)
            return
        case .userSessionActive:
            resumeAfterSafetyEvent(.userSessionResigned)
            return
        case .screenLocked, .systemSleep, .userSessionResigned, .appWillTerminate:
            meetingBlocks.insert(event)
            pendingMeeting = nil
        }
        stopAllVoicePreviews(reason: event == .appWillTerminate ? .quit : (event == .systemSleep ? .sleep : .screenLock))
        cancelPersonalVoiceRecording()
        voicePage.cancelLocalLoad()
        for cancel in voiceOperations.values { cancel() }
        voiceRefreshID = UUID()
        if event == .appWillTerminate {
            cancelXvcInstallation()
            endRecording()
            registrationID = UUID()
        } else {
            cancelHotkeyRecording()
        }
        let quitting = event == .appWillTerminate
        let wasRunning = isSessionRunning
        if let session = activeSession {
            closeSession(session, command: quitting && !sentHotkeyDown ? .stop : .lock)
        } else {
            resetSessionState()
        }
        if wasRunning && !quitting {
            lastNoticeMessage = "系统已锁定或休眠，翻译会话已自动停止并静音。"
        }
        if quitting {
            hotkeyController.unregister()
            hotkeyRegistered = false
            (engineClient as? EngineShutdownHandling)?.shutdown()
        }
    }

    public func clearBannerMessages() {
        if lastErrorMessage == nil && deviceAvailable { interruptionReason = nil }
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
            targetLanguage: globalTargetLanguage,
            inputDeviceSelection: inputDeviceSelection,
            monitorSpeakers: monitorSpeakers,
            hotkeyBinding: hotkeyBinding,
            hideHUDWhenIdle: hideHUDWhenIdle,
            meetingPromptEnabled: meetingPromptEnabled,
            enabledModels: enabledModels,
            defaultModel: defaultModel,
            backupModel: backupModel
        )
        if !(settingsStore is any MeetingPreferenceStoring) {
            settings.meetingPreferences = settingsStore.load().meetingPreferences
        }
        settings.allowOfflinePassthrough = allowOfflinePassthrough
        settings.geminiVoice = geminiVoice
        settings.personalVoiceProfileID = personalVoiceProfileID
        settings.personalVoiceProfileVersion = personalVoiceProfileVersion
        settings.personalVoiceTier = personalVoiceTier
        settings.selectedVoiceSource = selectedVoiceSource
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
            if isSessionRunning && !hotkeyBinding.isFnKey { stopSession() }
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
        isHotkeyHeld = false
        activeMeeting = nil
        pendingMeetingAppID = nil
        clearAttempt()
    }

    private func clearAttempt() {
        recoveryTimerScheduler.cancel()
        clearCaptionLinger()
        activeSession = nil
        phase = .stopped
        activeProfileID = nil
        isPreparingVoice = false
        switch personalVoice.status {
        case .ready, .preparing: restoreVoiceStatus()
        default: break
        }
        syncFnCheck()
        languageTimer.cancel()
        pendingLanguage = nil
        supportsLiveLanguage = false
        ignoredThroughTurn = nil
        deviceAvailable = true
        interruptionReason = nil
        pressInterrupted = false
        sentHotkeyDown = false
        interruptedHold = false
        suppressInterruptedCaptions = false
        transportState = .disconnected
        statusLabel = TransportState.disconnected.canonicalLabel
        activeRouteSummary = nil
        activeAECStatus = nil
        connectionDegradedMessage = nil
    }

    private func handleSessionNotification(sessionID: UUID, notification: EngineSessionNotification) {
        guard sessionID == activeSession?.sessionID else { return }

        switch notification {
        case let .message(message):
            handleIncomingMessage(message)
        case let .terminated(exitCode):
            if pendingLanguage != nil {
                stopUnconfirmedSwitch()
                return
            }
            recoverAfterInterruption(timedOut: false)
            if exitCode != 0 {
                let action = isSessionRunning ? "正在尝试恢复。" : "多次恢复失败，请重新启动会话。"
                lastErrorMessage = "翻译引擎意外退出（状态码：\(exitCode)），\(action)"
            }
        }
    }

    private func recoverAfterInterruption(timedOut: Bool) {
        let session = activeSession
        let command: EngineCommand = sentHotkeyDown ? .lock : .stop
        clearAttempt()
        if timedOut, let session {
            do { try session.send(command) } catch { session.terminate() }
        }

        let delays: [TimeInterval] = [1, 2, 4]
        guard retryCount < delays.count else {
            resetSessionState()
            lastErrorMessage = "翻译引擎多次恢复失败，请重新启动会话。"
            return
        }
        let delay = delays[retryCount]
        retryCount += 1
        let token = UUID()
        phase = .waiting(token)
        statusLabel = "正在恢复翻译会话（第 \(retryCount) 次）…"
        recoveryTimerScheduler.schedule(after: delay) { [weak self] in
            guard let self, case let .waiting(current) = self.phase, current == token else { return }
            self.phase = .stopped
            self.launchAttempt(meeting: self.activeMeeting)
            if !self.isSessionRunning { self.resetSessionState() }
        }
    }

    private func handleIncomingMessage(_ message: EngineIncomingMessage) {
        switch message {
        case .catalog, .personalVoices, .personalVoiceRuntime, .accepted, .ok: break
        case let .devices(snapshot):
            deviceSnapshot = snapshot
            reconcileMicrophone()

        case let .failure(code):
            let wasPressed = isHotkeyHeld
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
        case let .preparingVoice(stepMs):
            isPreparingVoice = true
            personalVoice.status = .preparing(stepMs: stepMs)
            statusLabel = "正在准备个人音色…"
            transportState = .connecting
        case let .voicePreparationFailed(code, _):
            let directory = personalVoice.runtime?.expectedDir ?? PersonalVoiceClient.defaultProfileRoot
                .deletingLastPathComponent().appendingPathComponent("xvc").path
            voiceFault(code, SessionFailureMapper.voiceRuntimeCodes.contains(code)
                ? .runtimeMissing(expectedDir: directory) : .preparationFailed)
            stopSession()
        case let .voiceTurnFaulted(_, reason, active, recommended):
            voiceFault(reason, .turnOverload(activeTier: PersonalVoiceStepTier(rawValue: active) ?? personalVoiceTier,
                                             recommendedTier: recommended.flatMap(PersonalVoiceStepTier.init(rawValue:))))
        case let .voiceWorkerFailed(code, _):
            voiceFault(code, .workerFailed)
        case .personalVoiceTaskResult: break
        case let .languageSwitchResult(id, target, status, throughTurn):
            finishLanguageSwitch(id: id, target: target, status: status, throughTurn: throughTurn)

        case let .sessionReady(targetLang, route, aecStatus, configuration, liveLanguage):
            guard case let .connecting(launch) = phase,
                  let language = LanguageCatalog.normalize(targetLang) else { return }
            recoveryTimerScheduler.cancel()
            isPreparingVoice = false
            if let configuration { activeProfileID = configuration.personalVoiceID }
            if let id = configuration?.personalVoiceID, let step = configuration?.personalVoiceStepMs {
                personalVoice.status = .ready(profileID: id, stepMs: step)
            }
            supportsLiveLanguage = liveLanguageEnabled && liveLanguage
            let confirmed = ConfirmedSession(targetLanguage: language, configuration: configuration)
            phase = .running(launch, confirmed, pendingLanguage: nil)
            activeRouteSummary = route
            activeAECStatus = aecStatus
            if transportState == .connecting || retryCount > 0 {
                transportState = .ready
                statusLabel = TransportState.ready.canonicalLabel
            }

        case let .stateChanged(state, stateLabel, _):
            let previousState = transportState
            transportState = state
            switch state {
            case .offlineMuted, .passthroughIdle, .passthroughLive:
                if state == .passthroughLive {
                    interruptedHold = false
                } else if state == .offlineMuted || (previousState != .passthroughIdle && previousState != .passthroughLive) {
                    interruptedHold = isPTTPressed
                }
                suppressInterruptedCaptions = true
                clearCaptionLinger()
                transcript = TranscriptState(turnGen: transcript.turnGen)
                statusLabel = state.canonicalLabel
            case .translating:
                interruptedHold = false
                suppressInterruptedCaptions = false
                statusLabel = stateLabel.isEmpty ? state.canonicalLabel : stateLabel
            default:
                statusLabel = stateLabel.isEmpty ? state.canonicalLabel : stateLabel
            }
            if case .connecting = phase, retryCount > 0 {
                transportState = .connecting
                statusLabel = "正在恢复翻译会话…"
            }
            if state == .disconnected {
                stopSession()
            } else if state.isLiveSpeaking {
                beginCaptionLingerHold()
            } else if state == .ready || state == .passthroughIdle {
                scheduleCaptionLingerDecayIfNeeded()
            }

        case let .languageChanged(targetLang, ready):
            guard !supportsLiveLanguage else { return }
            guard case let .running(launch, confirmed, pending) = phase,
                  let language = LanguageCatalog.normalize(targetLang) else { return }
            if !ready {
                phase = .running(launch, confirmed, pendingLanguage: language)
            } else if language == pending {
                var updated = confirmed
                updated.targetLanguage = language
                phase = .running(launch, updated, pendingLanguage: nil)
            }

        case let .transcriptUpdate(turnGen, isInput, text, languageCode, finished):
            if let ignoredThroughTurn, turnGen <= ignoredThroughTurn { return }
            guard !suppressInterruptedCaptions, turnGen >= transcript.turnGen else { return }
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
            if let ignoredThroughTurn, turnGen <= ignoredThroughTurn { return }
            guard turnGen >= transcript.turnGen else { return }
            self.turnsCompleted = turnsCompleted

        case let .deviceStatusChanged(reason, state):
            transportState = state
            statusLabel = state.canonicalLabel
            deviceAvailable = reason == .restored
            pressInterrupted = true
            clearCaptionLinger()
            if !deviceAvailable { interruptionReason = reason }
            if isRefreshingDevices {
                refreshPending = true
            } else {
                Task { await refreshDevices() }
            }

        case let .screenLockReleased(state):
            isHotkeyHeld = false
            sentHotkeyDown = false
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
            if message == "invalid_config" {
                handleIncomingMessage(.failure(code: message))
                return
            }
            if case let .running(launch, confirmed, .some) = phase {
                phase = .running(launch, confirmed, pendingLanguage: nil)
            }
            lastErrorMessage = SessionFailureMapper.chineseMessage(forSafeCode: message)

        case let .sessionStopped(turnsCompleted):
            self.turnsCompleted = turnsCompleted
            if pendingLanguage != nil {
                stopUnconfirmedSwitch()
                return
            }
            if let session = activeSession {
                closeSession(session, command: .stop)
            } else {
                resetSessionState()
            }
        }
    }
}

extension AppModel {
    func refreshProfiles(reconcile: Bool = true) async {
        guard !writing, !Task.isCancelled else { return }
        let token = UUID()
        voiceRefreshID = token
        do {
            let snapshot = try await voiceOperation { try await $0.catalog() }
            guard voiceRefreshID == token else { return }
            personalVoice.snapshot = snapshot
            personalVoice.profiles = snapshot.rows.map(\.summary)
            personalVoice.catalogError = nil
            if reconcile, let id = personalVoiceProfileID,
               !snapshot.rows.contains(where: { $0.id == id && $0.summary.formatVersion == personalVoiceProfileVersion }) {
                forgetProfile(id)
            }
            if case .awaitingCatalog(let profile) = personalVoice.step, !voiceAudioBusy {
                if let row = snapshot.rows.first(where: { $0.summary == profile }) {
                    editVoice(row, as: .new)
                } else {
                    personalVoice.catalogError = "profile_failed"
                }
            }
        } catch {
            guard voiceRefreshID == token, !(error is CancellationError) else { return }
            personalVoice.catalogError = voiceCode(error, fallback: "profile_failed")
        }
    }

    private func runtimeReady(_ token: UUID) async -> Bool {
        do {
            let runtime = try await voiceOperation { try await $0.checkRuntime() }
            guard interaction == token, !voiceChangesBlocked else { return false }
            personalVoice.runtime = runtime
            if runtime.ready {
                personalVoice.runtimeFault = nil
                personalVoice.installedDiskBytes = xvcInstaller.installedDiskBytes()
                if case .fault(let fault) = personalVoice.status, case .runtimeMissing = fault.kind { restoreVoiceStatus() }
                return true
            }
            throw EngineTransportError.personalVoiceFailed(code: runtime.errorCode ?? "runtime_unavailable")
        } catch {
            guard interaction == token, !Task.isCancelled else { return false }
            let code = voiceCode(error, fallback: "runtime_unavailable")
            let path = personalVoice.runtime?.expectedDir ?? PersonalVoiceClient.defaultProfileRoot
                .deletingLastPathComponent().appendingPathComponent("xvc").path
            personalVoice.runtimeFault = .init(code: code, message: SessionFailureMapper.chineseMessage(forSafeCode: code),
                kind: .runtimeMissing(expectedDir: path))
            return false
        }
    }

    func perform(_ intent: VoiceIntent) async {
        guard !voiceChangesBlocked, !writing, personalVoice.step == nil, requireIdleXvcInstaller() else { return }
        switch intent {
        case .record, .compare: guard !voiceAudioBusy else { return }
        default: break
        }
        let token = UUID()
        interaction = token
        stopAllVoicePreviews(reason: .voiceSwitch)
        guard await runtimeReady(token) else { return }
        switch intent {
        case .record:
            guard !voiceAudioBusy else { return }
            personalVoice.step = .consent
        case .compare(let voice):
            guard !voiceAudioBusy else { return }
            editVoice(voice, as: .compare)
        case .use(let voice):
            await refreshProfiles()
            guard token == interaction, personalVoice.catalogError == nil, !voiceChangesBlocked,
                  personalVoice.snapshot?.rows.contains(where: { $0.summary == voice.summary }) == true else { return }
            selectPersonalVoice(profileID: voice.id, version: voice.summary.formatVersion)
        case .recheck: break
        }
    }

    func editVoice(_ voice: NamedVoice, as editor: VoiceEditor) {
        guard !writing, let snapshot = personalVoice.snapshot,
              let row = snapshot.rows.first(where: { $0.summary == voice.summary }),
              editor != .delete || !deletionBlocked(voice.id) else { return }
        interaction = UUID()
        stopAllVoicePreviews(reason: .voiceSwitch)
        personalVoice.editorError = nil
        personalVoice.draft = ComparisonDraft(target: row, editor: editor, expected: snapshot.revision, input: row.name)
        personalVoice.step = .comparing
    }

    private var trimmedName: String {
        let scalars = (personalVoice.draft?.input ?? "").unicodeScalars
        return String(String.UnicodeScalarView(scalars.drop(while: { $0.properties.isWhitespace })
            .reversed().drop(while: { $0.properties.isWhitespace }).reversed()))
    }

    var nameError: String? {
        guard let draft = personalVoice.draft, draft.editor == .new || draft.editor == .rename else { return nil }
        let name = trimmedName
        if name.isEmpty { return "name_empty" }
        if personalVoice.snapshot?.rows.contains(where: {
            $0.id != draft.target.id && $0.name.utf8.elementsEqual(name.utf8)
        }) == true { return "name_duplicate" }
        return nil
    }

    func finishComparison(_ choice: SaveChoice) async {
        guard case .comparing = personalVoice.step, let draft = personalVoice.draft, !writing, nameError == nil,
              choice != .use || (!voiceChangesBlocked && requireIdleXvcInstaller()),
              draft.editor != .delete || !deletionBlocked(draft.target.id) else { return }
        let token = UUID()
        interaction = token
        let name = trimmedName
        let id = draft.target.id
        personalVoice.step = .submitting
        personalVoice.editorError = nil
        stopAllVoicePreviews(reason: .voiceSwitch)
        defer {
            if case .submitting = personalVoice.step { personalVoice.step = .comparing }
        }
        if choice == .use {
            guard await runtimeReady(token) else {
                if interaction == token { personalVoice.editorError = personalVoice.runtimeFault?.code }
                return
            }
        }
        guard token == interaction, !Task.isCancelled else { return }
        writing = true
        voiceRefreshID = UUID()
        var failure: String?
        do {
            if draft.editor == .delete {
                try await voiceOperation { try await $0.delete(draft.target, expected: draft.expected) }
                forgetProfile(id)
            } else if !name.utf8.elementsEqual(draft.target.name.utf8) {
                try await voiceOperation { try await $0.rename(draft.target, input: name, expected: draft.expected) }
            }
        } catch { failure = voiceCode(error, fallback: "profile_failed") }
        writing = false
        await refreshProfiles()
        guard case .submitting = personalVoice.step, personalVoice.draft?.target.id == id else { return }
        guard personalVoice.catalogError == nil, let snapshot = personalVoice.snapshot else {
            personalVoice.editorError = personalVoice.catalogError ?? "profile_failed"
            return
        }
        let row = snapshot.rows.first { $0.summary == draft.target.summary }
        if draft.editor == .delete, row == nil {
            cancelPersonalVoiceRecording()
            if failure == "cleanup_pending" { personalVoice.catalogError = failure }
            return
        }
        guard let row else { personalVoice.editorError = "profile_failed"; return }
        guard draft.editor != .delete, row.name.utf8.elementsEqual(name.utf8) else {
            personalVoice.draft = ComparisonDraft(target: row, editor: draft.editor, expected: snapshot.revision,
                                                 input: draft.input, sample: draft.sample)
            personalVoice.editorError = failure ?? "catalog_changed"
            return
        }
        if choice == .use, interaction == token, !voiceChangesBlocked {
            selectPersonalVoice(profileID: id, version: row.summary.formatVersion)
        }
        personalVoice.focusID = id
        cancelPersonalVoiceRecording()
    }

    func cancelPersonalVoiceRecording() {
        interaction = UUID()
        if let extractionID { voiceOperations[extractionID]?() }
        personalVoiceRecorder.cancel()
        personalVoice.step = nil
        personalVoice.draft = nil
        personalVoice.editorError = nil
        stopAllVoicePreviews(reason: .voiceSwitch)
    }

    func extractRecordedPersonalVoice(taskID: String, consentConfirmed: Bool) async -> Bool {
        guard !Task.isCancelled, !voiceAudioBusy, extractionID == nil, !writing else {
            voiceFault("session_active", .sessionActive)
            return false
        }
        guard consentConfirmed else {
            voiceFault("consent_required", .extractionFailed)
            return false
        }
        let token = UUID()
        interaction = token
        extractionID = token
        voiceRefreshID = UUID()
        personalVoice.step = .extracting(taskID)
        defer { extractionID = nil }
        do {
            let profile = try await voiceOperation(id: token) {
                try await $0.extractProfile(taskID: taskID, consentConfirmed: true)
            }
            personalVoiceRecorder.cancel()
            await refreshProfiles()
            guard token == interaction, !voiceAudioBusy else { return false }
            guard personalVoice.catalogError == nil,
                  let row = personalVoice.snapshot?.rows.first(where: { $0.summary == profile }) else {
                personalVoice.step = .awaitingCatalog(profile)
                return false
            }
            editVoice(row, as: .new)
            return true
        } catch {
            if interaction == token {
                personalVoiceRecorder.cancel()
                personalVoice.step = .rejected(voiceCode(error, fallback: "profile_failed"))
            }
            if meetingBlocks.isEmpty { await refreshProfiles() }
            return false
        }
    }

    // MARK: - Phase 2 Built-in X-VC Runtime Installer (F6)

    public func refreshXvcCacheMetadata() {
        personalVoice.cachedDownloadBytes = xvcInstaller.cachedBytes()
        if FileManager.default.fileExists(atPath: xvcInstaller.installRoot.path) {
            if personalVoice.installedDiskBytes == nil {
                personalVoice.installedDiskBytes = xvcInstaller.installedDiskBytes()
            }
        } else {
            personalVoice.installedDiskBytes = nil
        }
    }

    public func refreshXvcInstallerMetadata() {
        personalVoice.preflight = xvcInstaller.preflight()
        personalVoice.installedDiskBytes = xvcInstaller.installedDiskBytes()
        personalVoice.cachedDownloadBytes = xvcInstaller.cachedBytes()
    }

    public func dismissXvcInstallFailure() {
        guard case .failed = personalVoice.installerStatus else { return }
        refreshXvcCacheMetadata()
        personalVoice.installerStatus = .idle
    }

    public func openXvcInstallSheet() {
        guard !xvcLifecycleBlocked else {
            lastErrorMessage = XvcInstallerError.sessionActive.chineseMessage
            return
        }
        refreshXvcInstallerMetadata()
        personalVoice.showInstallSheet = true
    }

    @discardableResult
    public func startXvcOnlineInstall(source: XvcDownloadSource? = nil) -> Task<Void, Never>? {
        guard !xvcLifecycleBlocked else {
            lastErrorMessage = XvcInstallerError.sessionActive.chineseMessage
            return nil
        }
        let chosen = source ?? personalVoice.downloadSource
        personalVoice.downloadSource = chosen
        personalVoice.showInstallSheet = false
        interaction = UUID()
        personalVoice.installerStatus = .running(XvcInstallProgress(stage: .checking, source: chosen))
        stopAllVoicePreviews(reason: .voiceSwitch)
        xvcInstallGeneration &+= 1
        let generation = xvcInstallGeneration
        let installer = xvcInstaller
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            defer {
                if self.xvcInstallGeneration == generation {
                    self.xvcInstallTask = nil
                }
            }
            do {
                let status = try await installer.installOnline(source: chosen) { [weak self] progress in
                    Task { @MainActor [weak self] in
                        guard let self,
                              self.xvcInstallGeneration == generation,
                              case .running(let current) = self.personalVoice.installerStatus,
                              current.stage != .cancelling
                        else { return }
                        self.personalVoice.installerStatus = .running(progress)
                    }
                }
                guard self.xvcInstallGeneration == generation else { return }
                self.personalVoice.runtime = status
                self.personalVoice.runtimeFault = nil
                self.personalVoice.installedDiskBytes = installer.installedDiskBytes()
                self.personalVoice.cachedDownloadBytes = installer.cachedBytes()
                self.personalVoice.installerStatus = .idle
                if case .fault(let fault) = self.personalVoice.status, case .runtimeMissing = fault.kind {
                    self.restoreVoiceStatus()
                }
            } catch XvcInstallerError.cancelled, is CancellationError {
                guard self.xvcInstallGeneration == generation else { return }
                self.personalVoice.cachedDownloadBytes = installer.cachedBytes()
                self.personalVoice.installerStatus = .idle
            } catch let error as XvcInstallerError {
                guard self.xvcInstallGeneration == generation else { return }
                let cached = installer.cachedBytes()
                self.personalVoice.cachedDownloadBytes = cached
                self.personalVoice.installerStatus = .failed(XvcInstallFailure(
                    stage: self.currentInstallStage(fallback: .downloading),
                    code: error.code,
                    message: error.chineseMessage,
                    cachedBytes: cached
                ))
            } catch {
                guard self.xvcInstallGeneration == generation else { return }
                let cached = installer.cachedBytes()
                self.personalVoice.cachedDownloadBytes = cached
                self.personalVoice.installerStatus = .failed(XvcInstallFailure(
                    stage: self.currentInstallStage(fallback: .downloading),
                    code: "install_failed",
                    message: XvcInstallerError.ioFailed("unknown").chineseMessage,
                    cachedBytes: cached
                ))
            }
        }
        xvcInstallTask = task
        return task
    }

    @discardableResult
    public func importXvcLocalDirectory(_ directory: URL) -> Task<Void, Never>? {
        guard !xvcLifecycleBlocked else {
            lastErrorMessage = XvcInstallerError.sessionActive.chineseMessage
            return nil
        }
        personalVoice.showInstallSheet = false
        interaction = UUID()
        personalVoice.installerStatus = .running(XvcInstallProgress(stage: .importing))
        stopAllVoicePreviews(reason: .voiceSwitch)
        xvcInstallGeneration &+= 1
        let generation = xvcInstallGeneration
        let installer = xvcInstaller
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            defer {
                if self.xvcInstallGeneration == generation {
                    self.xvcInstallTask = nil
                }
            }
            do {
                let status = try await installer.importLocalDirectory(from: directory) { [weak self] progress in
                    Task { @MainActor [weak self] in
                        guard let self,
                              self.xvcInstallGeneration == generation,
                              case .running(let current) = self.personalVoice.installerStatus,
                              current.stage != .cancelling
                        else { return }
                        self.personalVoice.installerStatus = .running(progress)
                    }
                }
                guard self.xvcInstallGeneration == generation else { return }
                self.personalVoice.runtime = status
                self.personalVoice.runtimeFault = nil
                self.personalVoice.installedDiskBytes = installer.installedDiskBytes()
                self.personalVoice.installerStatus = .idle
                if case .fault(let fault) = self.personalVoice.status, case .runtimeMissing = fault.kind {
                    self.restoreVoiceStatus()
                }
            } catch XvcInstallerError.cancelled, is CancellationError {
                guard self.xvcInstallGeneration == generation else { return }
                self.personalVoice.installerStatus = .idle
            } catch let error as XvcInstallerError {
                guard self.xvcInstallGeneration == generation else { return }
                self.personalVoice.installerStatus = .failed(XvcInstallFailure(
                    stage: .importing,
                    code: error.code,
                    message: error.chineseMessage,
                    cachedBytes: installer.cachedBytes()
                ))
            } catch {
                guard self.xvcInstallGeneration == generation else { return }
                self.personalVoice.installerStatus = .failed(XvcInstallFailure(
                    stage: .importing,
                    code: "import_failed",
                    message: XvcInstallerError.unsafeArchive("import").chineseMessage,
                    cachedBytes: installer.cachedBytes()
                ))
            }
        }
        xvcInstallTask = task
        return task
    }

    public func cancelXvcInstallation() {
        guard case .running(let progress) = personalVoice.installerStatus,
              progress.stage.isCancellable,
              let task = xvcInstallTask
        else { return }
        personalVoice.installerStatus = .running(XvcInstallProgress(
            stage: .cancelling,
            completedBytes: progress.completedBytes,
            totalBytes: progress.totalBytes,
            source: progress.source
        ))
        task.cancel()
    }

    public func cancelXvcInstallationAndWait() async {
        let task = xvcInstallTask
        cancelXvcInstallation()
        await task?.value
    }

    public func clearXvcInstallCache() async {
        guard !isXvcInstallerBusy else { return }
        clearingXvcCache = true
        defer { clearingXvcCache = false }
        do {
            try await xvcInstaller.clearCache()
            if appError == XvcInstallerError.ioFailed("remove_staging").chineseMessage {
                appError = nil
            }
        } catch {
            lastErrorMessage = error.chineseMessage
        }
        let cached = xvcInstaller.cachedBytes()
        personalVoice.cachedDownloadBytes = cached
        if case .failed(let failure) = personalVoice.installerStatus {
            personalVoice.installerStatus = .failed(XvcInstallFailure(
                stage: failure.stage,
                code: failure.code,
                message: failure.message,
                cachedBytes: cached
            ))
        }
    }

    public func uninstallXvcRuntime() async -> Bool {
        guard !xvcLifecycleBlocked else {
            lastErrorMessage = XvcInstallerError.sessionActive.chineseMessage
            return false
        }
        personalVoice.showUninstallConfirm = false
        interaction = UUID()
        personalVoice.installerStatus = .running(XvcInstallProgress(stage: .uninstalling))
        stopAllVoicePreviews(reason: .voiceSwitch)
        do {
            try await xvcInstaller.uninstall()
            reconcileAfterRuntimeRemoval()
            personalVoice.cachedDownloadBytes = 0
            personalVoice.installerStatus = .idle
            return true
        } catch let error as XvcInstallerError {
            reconcilePartialUninstallFailure(code: error.code, message: error.chineseMessage)
            return false
        } catch {
            reconcilePartialUninstallFailure(
                code: "uninstall_failed",
                message: XvcInstallerError.ioFailed("uninstall").chineseMessage
            )
            return false
        }
    }

    private func reconcileAfterRuntimeRemoval() {
        personalVoice.runtime = nil
        personalVoice.runtimeFault = nil
        personalVoice.installedDiskBytes = nil
        if case .personal = selectedVoiceSource {
            changeVoice(.defaultVoice)
        } else {
            restoreVoiceStatus()
        }
    }

    private func reconcilePartialUninstallFailure(code: String, message: String) {
        let installDirExists = FileManager.default.fileExists(atPath: xvcInstaller.installRoot.path)
        if !installDirExists {
            reconcileAfterRuntimeRemoval()
        } else {
            personalVoice.installedDiskBytes = xvcInstaller.installedDiskBytes()
            personalVoice.runtime = PersonalVoiceRuntimeStatus(
                ready: false,
                errorCode: "invalid_runtime_path",
                expectedDir: xvcInstaller.installRoot.path,
                modelVersion: nil
            )
            personalVoice.runtimeFault = PersonalVoiceFault(
                code: "invalid_runtime_path",
                message: message,
                kind: .runtimeMissing(expectedDir: xvcInstaller.installRoot.path)
            )
        }
        let cached = xvcInstaller.cachedBytes()
        personalVoice.cachedDownloadBytes = cached
        personalVoice.installerStatus = .failed(XvcInstallFailure(
            stage: .uninstalling,
            code: code,
            message: message,
            cachedBytes: cached
        ))
    }

    public func openXvcDirectoryInFinder() {
        let dir = xvcInstaller.installRoot
        let target = FileManager.default.fileExists(atPath: dir.path)
            ? dir
            : dir.deletingLastPathComponent()
        NSWorkspace.shared.open(target)
    }

    private func currentInstallStage(fallback: XvcInstallStage) -> XvcInstallStage {
        if case .running(let progress) = personalVoice.installerStatus {
            return progress.stage
        }
        return fallback
    }
}
