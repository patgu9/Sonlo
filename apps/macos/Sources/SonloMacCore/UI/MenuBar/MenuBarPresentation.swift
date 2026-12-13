import AppKit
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

public enum MenuBarMicrophoneOption: Equatable, Sendable {
    case systemDefault(isSelected: Bool)
    case physical(name: String, isDefault: Bool, isSelected: Bool)
    case offline(name: String)
}

public struct MenuBarPresentation: Equatable, Sendable {
    private static let maxAlertNoticeLength = 42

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
            statusHeaderTitle = "Sonlo · \(model.statusLabel)"
        } else if !model.missingPrerequisites.isEmpty {
            statusHeaderTitle = "Sonlo · 待完成配置"
        } else {
            statusHeaderTitle = "Sonlo · 未启动"
        }
        let languageRootTitle = "翻译至\(LanguageCatalog.shortDisplayName(for: model.targetLanguage))"
        let primarySessionTitle = model.isSessionRunning ? "停止翻译会话" : "启动翻译会话"

        let statusSymbolName: String
        if model.transportState.isLiveSpeaking || model.isPTTPressed {
            statusSymbolName = "waveform.badge.mic"
        } else if model.isSessionRunning {
            statusSymbolName = "waveform.circle.fill"
        } else {
            statusSymbolName = "waveform"
        }

        var attentionItems: [MenuBarAttentionItem] = []
        if model.needsSessionRestartForAudioChange {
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

        let physicalMics = model.physicalMics
        let selectedMic = model.selectedInputDeviceName
        let isSelectedMicOffline: Bool
        if let selectedMic, model.deviceSnapshot != nil {
            isSelectedMicOffline = !physicalMics.contains(where: { $0.name == selectedMic })
        } else {
            isSelectedMicOffline = false
        }

        let microphoneRootTitle: String
        if let selectedMic {
            microphoneRootTitle = isSelectedMicOffline ? "麦克风：\(selectedMic)（离线）" : "麦克风：\(selectedMic)"
        } else if let defaultMic = model.deviceSnapshot?.physicalMics.first(where: \.isDefault) {
            microphoneRootTitle = "麦克风：\(defaultMic.name)（默认）"
        } else {
            microphoneRootTitle = "麦克风：跟随系统默认"
        }

        var microphoneOptions: [MenuBarMicrophoneOption] = [
            .systemDefault(isSelected: selectedMic == nil),
        ]
        for mic in physicalMics {
            microphoneOptions.append(
                .physical(
                    name: mic.name,
                    isDefault: mic.isDefault,
                    isSelected: selectedMic == mic.name
                )
            )
        }
        if let selectedMic, isSelectedMicOffline {
            microphoneOptions.append(.offline(name: selectedMic))
        }

        return MenuBarPresentation(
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
