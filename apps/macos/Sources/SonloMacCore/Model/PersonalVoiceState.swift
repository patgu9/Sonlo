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

public enum PersonalVoiceRuntimeDisplayState: Equatable, Sendable {
    case unchecked
    case ready
    case notInstalled
    case verificationFailed

    var title: String {
        switch self {
        case .unchecked: "未检查"
        case .ready: "已就绪"
        case .notInstalled: "未安装"
        case .verificationFailed: "校验失败"
        }
    }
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

public enum XvcDownloadSource: String, CaseIterable, Identifiable, Sendable {
    case official
    case chinaMirror

    public var id: String { rawValue }
    public var title: String {
        switch self {
        case .official: "官方源（推荐海外网络）"
        case .chinaMirror: "国内加速镜像"
        }
    }
    public var shortTitle: String {
        switch self {
        case .official: "官方源"
        case .chinaMirror: "国内镜像"
        }
    }
    public var subtitle: String {
        switch self {
        case .official: "Hugging Face 官方源，全程 SHA-256 校验"
        case .chinaMirror: "HF-Mirror 镜像源，适合中国大陆网络"
        }
    }
}

public enum XvcInstallStage: String, Equatable, Sendable {
    case checking
    case downloading
    case extracting
    case verifying
    case importing
    case uninstalling
    case cancelling

    public var title: String {
        switch self {
        case .checking: "检查环境"
        case .downloading: "下载权重包"
        case .extracting: "解压与组装"
        case .verifying: "校验与启用"
        case .importing: "导入本地目录"
        case .uninstalling: "正在卸载"
        case .cancelling: "正在取消"
        }
    }

    public var isCancellable: Bool {
        switch self {
        case .uninstalling, .cancelling: false
        case .checking, .downloading, .extracting, .verifying, .importing: true
        }
    }
}

public struct XvcInstallProgress: Equatable, Sendable {
    public let stage: XvcInstallStage
    public let completedBytes: Int64
    public let totalBytes: Int64
    public let bytesPerSecond: Double
    public let source: XvcDownloadSource?

    public init(
        stage: XvcInstallStage,
        completedBytes: Int64 = 0,
        totalBytes: Int64 = 0,
        bytesPerSecond: Double = 0,
        source: XvcDownloadSource? = nil
    ) {
        self.stage = stage
        self.completedBytes = completedBytes
        self.totalBytes = totalBytes
        self.bytesPerSecond = bytesPerSecond
        self.source = source
    }

    public var fractionCompleted: Double? {
        guard totalBytes > 0 else { return nil }
        return min(1.0, max(0.0, Double(completedBytes) / Double(totalBytes)))
    }
}

public struct XvcInstallFailure: Equatable, Sendable {
    public let stage: XvcInstallStage
    public let code: String
    public let message: String
    public let cachedBytes: Int64

    public init(stage: XvcInstallStage, code: String, message: String, cachedBytes: Int64 = 0) {
        self.stage = stage
        self.code = code
        self.message = message
        self.cachedBytes = cachedBytes
    }
}

public enum XvcInstallerStatus: Equatable, Sendable {
    case idle
    case running(XvcInstallProgress)
    case failed(XvcInstallFailure)

    public var isRunning: Bool {
        if case .running = self { return true }
        return false
    }
}

public struct XvcPreflightSnapshot: Equatable, Sendable {
    public let isAppleSilicon: Bool
    public let availableBytes: Int64?
    public let requiredBytes: Int64
    public let estimatedDiskBytes: Int64
    public let estimatedDownloadBytes: Int64
    public let installPath: String

    public var hasEnoughSpace: Bool {
        guard let availableBytes else { return false }
        return availableBytes >= requiredBytes
    }

    public var canInstall: Bool {
        isAppleSilicon && hasEnoughSpace
    }
}

@MainActor @Observable
public final class PersonalVoiceState {
    public var status: PersonalVoiceStatus = .idle
    public var profiles: [PersonalVoiceProfileSummary] = []
    var snapshot: VoiceCatalogSnapshot?
    var draft: ComparisonDraft?
    var step: RecordingStep?
    var editorError: String?
    var catalogError: String?
    var runtimeFault: PersonalVoiceFault?
    var focusID: String?
    public var preview: PersonalVoicePreviewMode?
    public var runtime: PersonalVoiceRuntimeStatus?
    public var installerStatus: XvcInstallerStatus = .idle
    public var downloadSource: XvcDownloadSource = .official
    public var installedDiskBytes: Int64?
    public var cachedDownloadBytes: Int64 = 0
    public var showInstallSheet = false
    public var showUninstallConfirm = false
    public var preflight: XvcPreflightSnapshot?
    public init() {}
}

struct VoiceCatalogSnapshot: Sendable, CustomDebugStringConvertible {
    let revision: String
    let rows: [NamedVoice]
    let canCreateKey: Bool
    var debugDescription: String { "VoiceCatalogSnapshot(<redacted>)" }
}

enum VoiceIntent { case record, compare(NamedVoice), use(NamedVoice), recheck }
enum SaveChoice { case saveOnly, use }
enum VoiceEditor { case new, compare, rename, delete }
struct ComparisonDraft: CustomDebugStringConvertible {
    let target: NamedVoice
    let editor: VoiceEditor
    var expected: String
    var input: String
    var sample = PersonalVoicePreviewSample.en
    var debugDescription: String { "ComparisonDraft(<redacted>)" }
}
enum RecordingStep {
    case consent, capturing(String), extracting(String), awaitingCatalog(PersonalVoiceProfileSummary)
    case comparing, submitting, rejected(String)
}
