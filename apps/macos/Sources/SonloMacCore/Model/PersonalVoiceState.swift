import Observation

public enum VoiceSourceSelection: Equatable, Hashable, Sendable {
    case defaultVoice
    case gemini(GeminiVoice)
    case personal(profileID: String, version: UInt16)
}

extension VoiceSourceSelection {
    static func validID(_ id: String) -> Bool {
        id.utf8.count == 32 && id.utf8.allSatisfy { (48...57).contains($0) || (97...102).contains($0) }
    }
}

public enum PersonalVoiceStatus: Equatable, Sendable {
    case idle, selected
    case preparing(stepMs: UInt16)
    case ready(profileID: String, stepMs: UInt16)
    case fault(PersonalVoiceFault)
}

public struct PersonalVoiceFault: Equatable, Sendable {
    public enum Kind: Equatable, Sendable {
        case runtimeMissing(expectedDir: String)
        case preparationFailed
        case turnOverload(activeTier: PersonalVoiceStepTier, recommendedTier: PersonalVoiceStepTier?)
        case workerFailed, sessionActive, extractionFailed, previewFailed, profileError
    }
    public let code: String
    public let message: String
    public let kind: Kind

    public var offersRetry: Bool { kind != .sessionActive }
    public var offersSteadyTierSwitch: Bool {
        if case .turnOverload(.lowLatency160, .steady200) = kind { return true }
        return false
    }
    public var offersDefaultVoiceFallback: Bool {
        switch kind {
        case .sessionActive, .extractionFailed, .previewFailed: false
        default: true
        }
    }
}

public enum PersonalVoicePreviewSample: String, CaseIterable, Identifiable, Sendable {
    case en, ja, zh
    public var id: String { rawValue }
    public var label: String {
        switch self {
        case .en: "English"
        case .ja: "日本語"
        case .zh: "中文"
        }
    }
}

public enum PersonalVoicePreviewMode: Equatable, Sendable {
    case original(PersonalVoicePreviewSample)
    case converted(profileID: String, sample: PersonalVoicePreviewSample)
}

@MainActor @Observable
public final class PersonalVoiceState {
    public var status: PersonalVoiceStatus = .idle
    public var profiles: [PersonalVoiceProfileSummary] = []
    public var preview: PersonalVoicePreviewMode?
    public var runtime: PersonalVoiceRuntimeStatus?
    public init() {}
}
