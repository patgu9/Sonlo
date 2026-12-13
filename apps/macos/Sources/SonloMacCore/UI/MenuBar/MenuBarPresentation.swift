import AppKit
import Foundation

public enum MenuBarItemIdentifier {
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
    public let primarySessionTitle: String
    public let statusSymbolName: String
    public let attentionItems: [MenuBarAttentionItem]
    public let microphoneRootTitle: String
    public let microphoneOptions: [MenuBarMicrophoneOption]
    public let languageRootTitle: String

    public init(
        primarySessionTitle: String,
        statusSymbolName: String,
        attentionItems: [MenuBarAttentionItem],
        microphoneRootTitle: String,
        microphoneOptions: [MenuBarMicrophoneOption],
        languageRootTitle: String
    ) {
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
        _ = model
        return MenuBarPresentation(
            primarySessionTitle: "",
            statusSymbolName: "",
            attentionItems: [],
            microphoneRootTitle: "",
            microphoneOptions: [],
            languageRootTitle: ""
        )
    }
}
