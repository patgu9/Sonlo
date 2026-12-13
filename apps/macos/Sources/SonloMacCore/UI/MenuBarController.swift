import AppKit
import Combine
import Foundation

@MainActor
public final class MenuBarController: NSObject {
    private let model: AppModel
    private let onOpenSettings: @MainActor (SettingsSection?) -> Void
    private let onQuit: @MainActor () -> Void
    private var cancellables: Set<AnyCancellable> = []

    public private(set) var statusItem: NSStatusItem?
    public private(set) var popover: NSPopover?
    public var isPopoverShown: Bool { false }
    public let menu: NSMenu = NSMenu()

    public init(
        model: AppModel,
        onOpenSettingsSection: @escaping @MainActor (SettingsSection?) -> Void,
        onQuit: @escaping @MainActor () -> Void = { NSApp.terminate(nil) }
    ) {
        self.model = model
        self.onOpenSettings = onOpenSettingsSection
        self.onQuit = onQuit
        super.init()
        menu.autoenablesItems = false
        bindModel()
        rebuildMenu()
    }

    public convenience init(
        model: AppModel,
        onOpenSettings: @escaping @MainActor () -> Void,
        onQuit: @escaping @MainActor () -> Void = { NSApp.terminate(nil) }
    ) {
        self.init(
            model: model,
            onOpenSettingsSection: { section in
                if let section {
                    model.selectedSection = section
                }
                onOpenSettings()
            },
            onQuit: onQuit
        )
    }

    private func bindModel() {
        Publishers.CombineLatest4(
            model.$transportState,
            model.$statusLabel,
            model.$targetLanguage,
            model.$isSessionRunning
        )
        .receive(on: RunLoop.main)
        .sink { [weak self] _, _, _, _ in
            self?.updateStatusIcon()
            self?.rebuildMenu()
        }
        .store(in: &cancellables)

        model.$lastErrorMessage
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                self?.rebuildMenu()
            }
            .store(in: &cancellables)
    }

    public func installStatusItem() {
        guard statusItem == nil else { return }
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        item.menu = menu
        self.statusItem = item
        updateStatusIcon()
        rebuildMenu()
    }

    private func updateStatusIcon() {
        guard let button = statusItem?.button else { return }
        let symbolName: String
        if model.transportState.isLiveSpeaking {
            symbolName = "waveform.badge.mic"
        } else if model.isSessionRunning {
            symbolName = "waveform.circle.fill"
        } else {
            symbolName = "waveform"
        }

        let image = NSImage(systemSymbolName: symbolName, accessibilityDescription: "Sonlo 实时语音翻译")
            ?? NSImage(systemSymbolName: "waveform", accessibilityDescription: "Sonlo")
        image?.isTemplate = true
        button.image = image
        button.toolTip = "Sonlo · \(model.statusLabel)"
    }

    public func rebuildMenu() {
        menu.removeAllItems()

        let statusTitle = "状态：\(model.statusLabel)"
        let statusHeader = NSMenuItem(title: statusTitle, action: nil, keyEquivalent: "")
        statusHeader.isEnabled = false
        menu.addItem(statusHeader)

        if let route = model.activeRouteSummary, model.isSessionRunning {
            let routeItem = NSMenuItem(title: "输出通道：\(route)", action: nil, keyEquivalent: "")
            routeItem.isEnabled = false
            menu.addItem(routeItem)
        }

        if let error = model.lastErrorMessage, !error.isEmpty {
            let errItem = NSMenuItem(title: "提示：\(error)", action: nil, keyEquivalent: "")
            errItem.isEnabled = false
            menu.addItem(errItem)
        }

        menu.addItem(.separator())

        let toggleTitle = model.isSessionRunning ? "停止翻译会话" : "启动翻译会话"
        let toggleItem = NSMenuItem(title: toggleTitle, action: #selector(handleToggleSession), keyEquivalent: "")
        toggleItem.target = self
        toggleItem.isEnabled = true
        menu.addItem(toggleItem)

        let currentLangName = LanguageCatalog.displayName(for: model.targetLanguage)
        let languageRoot = NSMenuItem(title: "目标语言：\(currentLangName)", action: nil, keyEquivalent: "")
        let languageSubmenu = NSMenu(title: "目标语言")
        for lang in LanguageCatalog.quickMenuLanguages {
            let item = NSMenuItem(
                title: lang.menuDisplayTitle,
                action: #selector(handleSelectLanguage(_:)),
                keyEquivalent: ""
            )
            item.target = self
            item.representedObject = lang.code
            item.state = (lang.code == model.targetLanguage) ? .on : .off
            languageSubmenu.addItem(item)
        }
        languageSubmenu.addItem(.separator())
        let moreLangItem = NSMenuItem(
            title: "更多语言设置…",
            action: #selector(handleOpenAudioSettings),
            keyEquivalent: ""
        )
        moreLangItem.target = self
        languageSubmenu.addItem(moreLangItem)

        languageRoot.submenu = languageSubmenu
        menu.addItem(languageRoot)

        menu.addItem(.separator())

        let settingsItem = NSMenuItem(title: "设置…", action: #selector(handleOpenSettings), keyEquivalent: ",")
        settingsItem.keyEquivalentModifierMask = [.command]
        settingsItem.target = self
        menu.addItem(settingsItem)

        let quitItem = NSMenuItem(title: "退出 Sonlo", action: #selector(handleQuitMenuItem), keyEquivalent: "q")
        quitItem.keyEquivalentModifierMask = [.command]
        quitItem.target = self
        menu.addItem(quitItem)
    }

    public func togglePopover() {}

    public func openPopover() {}

    public func closePopover() {}

    public func handlePrimaryStartOrStopAction() {}

    public func handleOpenSettings(section: SettingsSection? = nil) {
        _ = section
    }

    public func handleQuit() {}

    @objc private func handleToggleSession() {
        if model.isSessionRunning {
            model.stopSession()
            return
        }

        model.refreshPermissionStatus()
        if model.microphonePermission != .authorized {
            onOpenSettings(.audio)
            return
        }

        if !model.hasAPIKey {
            onOpenSettings(.apiKey)
            return
        }

        model.startSession()
        if !model.isSessionRunning && !model.hasAPIKey {
            onOpenSettings(.apiKey)
        }
    }

    @objc private func handleSelectLanguage(_ sender: NSMenuItem) {
        guard let code = sender.representedObject as? String else { return }
        model.setTargetLanguage(code)
    }

    @objc private func handleOpenAudioSettings() {
        onOpenSettings(.audio)
    }

    @objc private func handleOpenSettings() {
        onOpenSettings(nil)
    }

    @objc private func handleQuitMenuItem() {
        model.handleSystemSafetyEvent(.appWillTerminate)
        onQuit()
    }
}
