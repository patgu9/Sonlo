import Combine
import Foundation

public enum SettingsSection: String, CaseIterable, Identifiable, Sendable {
    case overview
    case audioAndLanguage
    case apiKey
    case permissionsAndDevices

    public var id: String { rawValue }

    public var title: String {
        ""
    }

    public var symbolName: String {
        ""
    }
}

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
        false
    }
}

public enum SessionFailureMapper {
    public static func chineseMessage(forSafeCode code: String) -> String {
        ""
    }
}

@MainActor
public final class AppModel: ObservableObject {
    @Published public var selectedSection: SettingsSection = .overview

    @Published public private(set) var targetLanguage: String = LanguageCatalog.defaultCode
    @Published public private(set) var selectedInputDeviceName: String? = nil
    @Published public private(set) var monitorSpeakers: Bool = false
    @Published public private(set) var hotkeyPreset: HotkeyPreset = .optionSpace
    @Published public private(set) var hotkeyRegistered: Bool = false

    @Published public private(set) var hasAPIKey: Bool = false
    @Published public private(set) var microphonePermission: MicrophoneAuthorizationState = .notDetermined

    @Published public private(set) var deviceSnapshot: FfiDeviceSnapshot? = nil
    @Published public private(set) var isRefreshingDevices: Bool = false

    @Published public private(set) var transportState: TransportState = .disconnected
    @Published public private(set) var statusLabel: String = ""
    @Published public private(set) var isSessionRunning: Bool = false
    @Published public private(set) var isPTTPressed: Bool = false
    @Published public private(set) var activeRouteSummary: String? = nil
    @Published public private(set) var activeAECStatus: String? = nil
    @Published public private(set) var turnsCompleted: Int = 0
    @Published public private(set) var transcript: TranscriptState = TranscriptState()
    @Published public private(set) var connectionDegradedMessage: String? = nil
    @Published public private(set) var lastErrorMessage: String? = nil
    @Published public private(set) var lastNoticeMessage: String? = nil

    public var shouldShowHUD: Bool {
        false
    }

    public var virtualMicReady: Bool {
        false
    }

    public var physicalMics: [FfiAudioDevice] {
        []
    }

    public var canStartSession: Bool {
        false
    }

    public init(
        settingsStore: any SettingsStoring = UserDefaultsSettingsStore(),
        keychainStore: any KeychainStoring = SystemKeychainStore(),
        microphonePermissionProvider: any MicrophonePermissionProviding = SystemMicrophonePermissionProvider(),
        hotkeyController: any HotkeyControlling = CarbonHotkeyController(),
        engineClient: any EngineClientControlling = ProcessEngineClient()
    ) {
        _ = (settingsStore, keychainStore, microphonePermissionProvider, hotkeyController, engineClient)
    }

    public func refreshPermissionStatus() {}
    public func requestMicrophonePermission() async {}
    public func openMicrophoneSystemSettings() {}
    public func openAudioMIDISetup() {}

    public func setTargetLanguage(_ code: String) {}
    public func setSelectedInputDevice(_ deviceName: String?) {}
    public func setMonitorSpeakers(_ enabled: Bool) {}
    public func setHotkeyPreset(_ preset: HotkeyPreset) {}

    public func saveAPIKey(_ rawKey: String) {}
    public func deleteAPIKey() {}

    public func refreshDevices() async {}

    public func startSession() {}
    public func stopSession() {}
    public func toggleSession() {}

    public func handleHotkeyPressed() {}
    public func handleHotkeyReleased() {}
    public func handleSystemSafetyEvent(_ event: SystemSafetyEvent) {}
    public func clearBannerMessages() {}
}
