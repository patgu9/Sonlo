import AppKit
import CryptoKit
import Foundation

public enum MenuBarItemIdentifier {
    public static let statusHeader = NSUserInterfaceItemIdentifier("sonlo.menu.statusHeader")
    public static let configurationHeader = NSUserInterfaceItemIdentifier("sonlo.menu.configurationHeader")
    public static let modelMenu = NSUserInterfaceItemIdentifier("sonlo.menu.modelMenu")
    public static let manageModels = NSUserInterfaceItemIdentifier("sonlo.menu.model.manageModels")
    public static let openSettings = NSUserInterfaceItemIdentifier("sonlo.menu.openSettings")
    public static let toggleSession = NSUserInterfaceItemIdentifier("sonlo.menu.toggleSession")
    public static let restartSession = NSUserInterfaceItemIdentifier("sonlo.menu.restartSession")
    public static let alertNotice = NSUserInterfaceItemIdentifier("sonlo.menu.alertNotice")
    public static let microphoneMenu = NSUserInterfaceItemIdentifier("sonlo.menu.microphoneMenu")
    public static let microphoneSystemDefault = NSUserInterfaceItemIdentifier("sonlo.menu.microphone.systemDefault")
    public static let refreshDevices = NSUserInterfaceItemIdentifier("sonlo.menu.microphone.refreshDevices")
    public static let languageMenu = NSUserInterfaceItemIdentifier("sonlo.menu.languageMenu")
    public static let moreLanguages = NSUserInterfaceItemIdentifier("sonlo.menu.language.moreLanguages")
    public static let checkForUpdates = NSUserInterfaceItemIdentifier("sonlo.menu.checkForUpdates")
    public static let quit = NSUserInterfaceItemIdentifier("sonlo.menu.quit")

    public static func prerequisite(_ prerequisite: SetupPrerequisite) -> NSUserInterfaceItemIdentifier {
        NSUserInterfaceItemIdentifier("sonlo.menu.prerequisite.\(prerequisite.rawValue)")
    }
}

public enum MenuBarAttentionItem: Equatable, Sendable {
    case restartSessionForAudioChange
    case missingPrerequisite(SetupPrerequisite)
    case alertNotice(String)
}

public struct MenuBarMicrophoneOption: Equatable, Identifiable, Sendable {
    public let id: String
    let title: String
    let uid: String?
    let isSelected: Bool

    var selectable: Bool { id.isEmpty || uid != nil }

    @MainActor
    static func rows(for model: AppModel) -> [Self] {
        let selected = model.selectedInputDeviceSelection
        let mics = model.physicalMics
        let fixedMatches = model.inputDeviceSelection.uid.map { uid in
            mics.indices.filter { mics[$0].uid.utf8.elementsEqual(uid.utf8) }
        } ?? []
        var rows = [Self(id: "", title: "跟随系统默认麦克风", uid: nil, isSelected: selected.isEmpty)]
        let groups = Dictionary(grouping: mics, by: \.name)
        for (index, mic) in mics.enumerated() {
            let usable = model.usableMicrophone(uid: mic.uid) != nil
            let isSelected = fixedMatches.count == 1 && fixedMatches.first == index
            let id = usable || isSelected ? InputDeviceSelection.tag(for: mic.uid) : "invalid:\(index)"
            var title = mic.name
            if let peers = groups[mic.name], peers.count > 1, usable {
                title += "（设备 \(hint(for: mic, among: peers))）"
            }
            if mic.isDefault { title += "（默认）" }
            if !usable { title += "（不可固定）" }
            rows.append(Self(id: id, title: title, uid: usable ? mic.uid : nil, isSelected: isSelected))
        }
        if let name = model.selectedInputDeviceName, fixedMatches.count != 1 {
            let suffix: String
            switch model.inputDeviceSelection {
            case .ambiguous: suffix = "（请重新选择）"
            case .fixed where !fixedMatches.isEmpty: suffix = "（不可固定）"
            case .legacy where model.deviceSnapshot == nil: suffix = "（待确认）"
            case .legacy:
                let present = mics.contains { $0.name.utf8.elementsEqual(name.utf8) }
                suffix = present ? "（不可固定）" : "（离线）"
            default: suffix = model.deviceSnapshot == nil ? "" : "（离线）"
            }
            rows.append(Self(id: selected, title: name + suffix, uid: nil, isSelected: true))
        }
        return rows
    }

    private static func hint(for mic: FfiAudioDevice, among peers: [FfiAudioDevice]) -> String {
        func digest(_ uid: String) -> String {
            SHA256.hash(data: Data(uid.utf8)).map { String(format: "%02X", $0) }.joined()
        }
        let hash = digest(mic.uid)
        let others = peers.filter { !$0.uid.utf8.elementsEqual(mic.uid.utf8) }.map { digest($0.uid) }
        var length = 6
        while length < hash.count && others.contains(where: { $0.hasPrefix(hash.prefix(length)) }) {
            length += 1
        }
        return String(hash.prefix(length))
    }
}

public struct MenuBarPresentation: Equatable, Sendable, CustomDebugStringConvertible {
    public var debugDescription: String { "MenuBarPresentation(<redacted>)" }

    private static let maxAlertNoticeLength = 42

    public let configurationHeaderTitle: String
    public let statusHeaderTitle: String
    public let statusToolTip: String
    public let primarySessionSymbolName: String
    public let modelRootTitle: String
    public let primarySessionTitle: String
    public let statusSymbolName: String
    public let attentionItems: [MenuBarAttentionItem]
    public let microphoneRootTitle: String
    public let microphoneOptions: [MenuBarMicrophoneOption]
    public let languageRootTitle: String

    public init(
        configurationHeaderTitle: String = "翻译配置",
        statusHeaderTitle: String,
        statusToolTip: String,
        primarySessionSymbolName: String,
        modelRootTitle: String,
        primarySessionTitle: String,
        statusSymbolName: String,
        attentionItems: [MenuBarAttentionItem],
        microphoneRootTitle: String,
        microphoneOptions: [MenuBarMicrophoneOption],
        languageRootTitle: String
    ) {
        self.configurationHeaderTitle = configurationHeaderTitle
        self.statusHeaderTitle = statusHeaderTitle
        self.statusToolTip = statusToolTip
        self.primarySessionSymbolName = primarySessionSymbolName
        self.modelRootTitle = modelRootTitle
        self.primarySessionTitle = primarySessionTitle
        self.statusSymbolName = statusSymbolName
        self.attentionItems = attentionItems
        self.microphoneRootTitle = microphoneRootTitle
        self.microphoneOptions = microphoneOptions
        self.languageRootTitle = languageRootTitle
    }

    @MainActor
    public init(model: AppModel) {
        self = Self.make(from: model)
    }

    @MainActor
    public static func make(from model: AppModel) -> MenuBarPresentation {
        let statusHeaderTitle: String
        if model.isSessionRunning {
            statusHeaderTitle = "Sonlo · \(model.deviceMessage ?? model.mutePrompt ?? model.statusLabel)"
        } else if !model.missingPrerequisites.isEmpty {
            statusHeaderTitle = "Sonlo · 待完成配置"
        } else {
            statusHeaderTitle = "Sonlo · 未启动"
        }
        let languageRootTitle = "翻译至\(LanguageCatalog.shortDisplayName(for: model.targetLanguage))"
        let primarySessionTitle = model.isSessionRunning ? "停止翻译会话" : "启动翻译会话"

        let statusSymbolName: String
        if !model.deviceAvailable {
            statusSymbolName = "mic.slash.fill"
        } else if model.transportState.isLiveSpeaking || (model.isPTTPressed && model.mutePrompt == nil) {
            statusSymbolName = "waveform.badge.mic"
        } else if model.isSessionRunning {
            statusSymbolName = "waveform.circle.fill"
        } else {
            statusSymbolName = "waveform"
        }

        var attentionItems: [MenuBarAttentionItem] = []
        if model.needsSessionRestart {
            attentionItems.append(.restartSessionForAudioChange)
        }
        for prerequisite in model.missingPrerequisites {
            attentionItems.append(.missingPrerequisite(prerequisite))
        }
        if let summary = formatAlertSummary(model.connectionDegradedMessage)
            ?? formatAlertSummary(model.lastErrorMessage)
        {
            attentionItems.append(.alertNotice(summary))
        }

        let microphoneOptions = MenuBarMicrophoneOption.rows(for: model)
        let microphoneRootTitle: String
        if let unresolved = microphoneOptions.first(where: { $0.isSelected && !$0.selectable }) {
            microphoneRootTitle = "麦克风：\(unresolved.title)"
        } else if let selectedMic = model.selectedInputDeviceName {
            microphoneRootTitle = "麦克风：\(selectedMic)"
        } else if let defaultMic = model.deviceSnapshot?.physicalMics.first(where: \.isDefault) {
            microphoneRootTitle = "麦克风：\(defaultMic.name)（默认）"
        } else {
            microphoneRootTitle = "麦克风：跟随系统默认"
        }

        return MenuBarPresentation(
            configurationHeaderTitle: configurationTitle(model),
            statusHeaderTitle: statusHeaderTitle,
            statusToolTip: "\(statusHeaderTitle) · \(languageRootTitle)",
            primarySessionSymbolName: model.isSessionRunning ? "stop.fill" : "play.fill",
            modelRootTitle: "翻译服务：\(model.defaultModel?.title ?? "未配置")",
            primarySessionTitle: primarySessionTitle,
            statusSymbolName: statusSymbolName,
            attentionItems: attentionItems,
            microphoneRootTitle: microphoneRootTitle,
            microphoneOptions: microphoneOptions,
            languageRootTitle: languageRootTitle
        )
    }

    @MainActor
    private static func configurationTitle(_ model: AppModel) -> String {
        let session = model.confirmedSession
        if let name = model.preparingName { return "正在准备「\(name)」…" }
        guard let session else { return "翻译配置" }
        let language = LanguageCatalog.shortDisplayName(for: session.targetLanguage)
        guard let config = session.configuration else { return "当前：\(language) · 其他配置未知" }
        let input = config.inputDevice ?? "输入未知"
        let monitor = config.monitorSpeakers ? "监听开" : "监听关"
        let voice = config.personalVoiceID.map { id in
            let step = config.personalVoiceStepMs.map { "\($0) ms" } ?? "档位未知"
            return "我的音色 · " + model.profileName(id) + " · " + step
        } ?? (config.voice?.name ?? "默认音色")
        return "当前：\(config.pipeline.title) · \(language) · \(input) · \(monitor) · \(voice)" + (model.showNextVoice ? " · 下次启动：" + model.nextVoiceTitle : "")
    }

    static func formatAlertSummary(_ raw: String?) -> String? {
        guard let raw else { return nil }
        let singleLine = raw
            .components(separatedBy: .newlines)
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
            .joined(separator: " ")
        guard !singleLine.isEmpty else { return nil }
        guard singleLine.count > maxAlertNoticeLength else { return singleLine }
        return String(singleLine.prefix(maxAlertNoticeLength)).trimmingCharacters(in: .whitespaces) + "…"
    }
}
