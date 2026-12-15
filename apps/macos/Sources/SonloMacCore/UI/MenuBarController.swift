import AppKit
import Foundation
import Observation

@MainActor
public final class MenuBarController: NSObject, NSMenuDelegate {
    private let model: AppModel
    private let onOpenSettings: @MainActor (SettingsSection?) -> Void
    private let onCheckForUpdates: @MainActor () -> Void
    private let onQuit: @MainActor () -> Void
    private var deviceRefreshTask: Task<Void, Never>?
    private var needsRebuildAfterMenuClose = false

    private var configurationHeaderItem: NSMenuItem?
    private var statusHeaderItem: NSMenuItem?
    private var renderedTargetLanguage: String?
    private var microphoneMenuItem: NSMenuItem?
    private let modelSubmenu = NSMenu(title: "翻译服务")
    private var modelMenuItem: NSMenuItem?
    private var renderedModels: [TranslationModel]?
    private var languageMenuItem: NSMenuItem?
    private var renderedMicrophoneRootTitle: String?
    private var renderedMicrophoneOptions: [MenuBarMicrophoneOption]?
    private let microphoneSubmenu: NSMenu = NSMenu(title: "输入麦克风")
    private let languageSubmenu: NSMenu = NSMenu(title: "目标语言")

    public private(set) var statusItem: NSStatusItem?
    public let menu: NSMenu = NSMenu()
    public private(set) var isMenuOpen: Bool = false

    public init(
        model: AppModel,
        onOpenSettingsSection: @escaping @MainActor (SettingsSection?) -> Void,
        onCheckForUpdates: (@MainActor () -> Void)? = nil,
        onQuit: @escaping @MainActor () -> Void = { NSApp.terminate(nil) },
        activateApplication: @escaping @MainActor () -> Void = {
            NSApp.activate(ignoringOtherApps: true)
        }
    ) {
        self.model = model
        self.onOpenSettings = onOpenSettingsSection
        self.onCheckForUpdates = onCheckForUpdates ?? {
            activateApplication()
            let alert = NSAlert()
            alert.alertStyle = .informational
            alert.messageText = "当前已是最新版本"
            alert.informativeText = "当前已为最新版本，暂未接入自动更新服务。"
            alert.addButton(withTitle: "好")
            _ = alert.runModal()
        }
        self.onQuit = onQuit
        super.init()

        menu.autoenablesItems = false
        menu.delegate = self
        microphoneSubmenu.autoenablesItems = false
        modelSubmenu.autoenablesItems = false
        languageSubmenu.autoenablesItems = false

        rebuildMenu()
        startObserving()
    }

    public func installStatusItem() {
        guard statusItem == nil else { return }
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        item.menu = menu
        self.statusItem = item
        updateStatusIcon()
        rebuildMenu()
    }

    public func dismissMenu() {
        menu.cancelTracking()
        isMenuOpen = false
    }

    public func handlePrimaryStartOrStopAction() {
        if model.isSessionRunning {
            model.stopSession()
            updateStatusIcon()
            if isMenuOpen {
                needsRebuildAfterMenuClose = true
            } else {
                rebuildMenu()
            }
            return
        }

        if let missingSection = model.requestStartOrRouteToSetup() {
            dismissMenu()
            onOpenSettings(missingSection)
            return
        }

        updateStatusIcon()
        if isMenuOpen {
            needsRebuildAfterMenuClose = true
        } else {
            rebuildMenu()
        }
    }

    public func handleOpenSettings(section: SettingsSection? = nil) {
        dismissMenu()
        onOpenSettings(section)
    }

    public func handleCheckForUpdates() {
        dismissMenu()
        onCheckForUpdates()
    }

    public func handleQuit() {
        dismissMenu()
        model.handleSystemSafetyEvent(.appWillTerminate)
        onQuit()
    }

    public func menuNeedsUpdate(_ menu: NSMenu) {
        guard menu === self.menu else { return }
        model.refreshPermissionStatus()
        rebuildMenu()
        scheduleDeviceRefresh()
    }

    public func menuWillOpen(_ menu: NSMenu) {
        guard menu === self.menu else { return }
        isMenuOpen = true
    }

    public func menuDidClose(_ menu: NSMenu) {
        guard menu === self.menu else { return }
        isMenuOpen = false
        guard needsRebuildAfterMenuClose else { return }
        Task { @MainActor [weak self] in
            guard let self, !self.isMenuOpen, self.needsRebuildAfterMenuClose else { return }
            self.needsRebuildAfterMenuClose = false
            self.rebuildMenu()
        }
    }

    private func startObserving() {
        withObservationTracking {
            _ = model.transportState
            _ = model.statusLabel
            _ = model.deviceMessage
            _ = model.isSessionRunning
            _ = model.isPTTPressed
            _ = model.hotkeyHeld
            _ = model.targetLanguage
            _ = model.inputDeviceSelection
            _ = model.monitorSpeakers
            _ = model.hotkeyRegistered
            _ = model.enabledModels
            _ = model.defaultModel
            _ = model.hasAPIKey
            _ = model.microphonePermission
            _ = model.deviceSnapshot
            _ = model.connectionDegradedMessage
            _ = model.lastErrorMessage
            _ = model.needsSessionRestart
            _ = model.confirmedSession
        } onChange: { [weak self] in
            Task { @MainActor [weak self] in
                guard let self else { return }
                let presentation = MenuBarPresentation.make(from: self.model)
                self.updateStatusIcon(using: presentation)
                if self.isMenuOpen {
                    self.needsRebuildAfterMenuClose = true
                    if self.statusHeaderItem?.title != presentation.statusHeaderTitle {
                        self.statusHeaderItem?.title = presentation.statusHeaderTitle
                    }
                    if self.configurationHeaderItem?.title != presentation.configurationHeaderTitle {
                        self.configurationHeaderItem?.title = presentation.configurationHeaderTitle
                    }
                    if self.modelMenuItem?.title != presentation.modelRootTitle {
                        self.modelMenuItem?.title = presentation.modelRootTitle
                    }
                    self.updateLanguageSubmenuInPlace(using: presentation)
                    self.updateMicrophoneSubmenuInPlace(using: presentation)
                    self.updateModelSubmenu()
                    self.updateSwitchAvailability()
                } else {
                    self.rebuildMenu(using: presentation)
                }
                self.startObserving()
            }
        }
    }

    private func scheduleDeviceRefresh() {
        guard deviceRefreshTask == nil else { return }
        deviceRefreshTask = Task { @MainActor [weak self] in
            defer { self?.deviceRefreshTask = nil }
            await self?.model.refreshDevices()
        }
    }

    private func menuSymbolImage(_ symbolName: String) -> NSImage? {
        let image = NSImage(systemSymbolName: symbolName, accessibilityDescription: nil)
        image?.isTemplate = true
        return image
    }

    private func updateStatusIcon(using snapshot: MenuBarPresentation? = nil) {
        guard let button = statusItem?.button else { return }
        let presentation = snapshot ?? MenuBarPresentation.make(from: model)
        let image = NSImage(systemSymbolName: presentation.statusSymbolName, accessibilityDescription: presentation.statusToolTip)
            ?? NSImage(systemSymbolName: "waveform", accessibilityDescription: presentation.statusToolTip)
        image?.isTemplate = true
        button.image = image
        button.toolTip = presentation.statusToolTip
    }

    private func updateMicrophoneSubmenuInPlace(using snapshot: MenuBarPresentation? = nil) {
        let presentation = snapshot ?? MenuBarPresentation.make(from: model)
        if renderedMicrophoneRootTitle != presentation.microphoneRootTitle {
            microphoneMenuItem?.title = presentation.microphoneRootTitle
            renderedMicrophoneRootTitle = presentation.microphoneRootTitle
        }
        let options = presentation.microphoneOptions
        guard let previous = renderedMicrophoneOptions, previous.count == options.count,
              zip(previous, options).allSatisfy({ $0.id == $1.id && $0.selectable == $1.selectable }) else {
            populateMicrophoneSubmenu(microphoneSubmenu, with: options)
            return
        }
        for (option, item) in zip(options, microphoneSubmenu.items) {
            if item.title != option.title { item.title = option.title }
            item.state = option.isSelected ? .on : .off
            item.isEnabled = option.selectable && !model.isPTTPressed
        }
        renderedMicrophoneOptions = options
    }

    private func rebuildMenu(using snapshot: MenuBarPresentation? = nil) {
        needsRebuildAfterMenuClose = false
        let presentation = snapshot ?? MenuBarPresentation.make(from: model)

        // Detach persistent submenus before clearing top-level items so AppKit clears supermenu links first.
        microphoneMenuItem?.submenu = nil
        languageMenuItem?.submenu = nil
        modelMenuItem?.submenu = nil
        menu.removeAllItems()

        let statusHeader = NSMenuItem.sectionHeader(title: presentation.statusHeaderTitle)
        statusHeader.identifier = MenuBarItemIdentifier.statusHeader
        statusHeaderItem = statusHeader
        menu.addItem(statusHeader)

        let toggleSessionItem = NSMenuItem(
            title: presentation.primarySessionTitle,
            action: #selector(handleToggleSessionAction(_:)),
            keyEquivalent: ""
        )
        toggleSessionItem.target = self
        toggleSessionItem.image = menuSymbolImage(presentation.primarySessionSymbolName)
        toggleSessionItem.identifier = MenuBarItemIdentifier.toggleSession
        menu.addItem(toggleSessionItem)

        for attention in presentation.attentionItems {
            switch attention {
            case .restartSessionForAudioChange:
                let item = NSMenuItem(
                    title: "重启会话以生效",
                    action: #selector(handleRestartSessionAction(_:)),
                    keyEquivalent: ""
                )
                item.target = self
                item.image = menuSymbolImage("arrow.triangle.2.circlepath")
                item.identifier = MenuBarItemIdentifier.restartSession
                menu.addItem(item)

            case let .missingPrerequisite(prerequisite):
                let item = NSMenuItem(
                    title: "待完成：\(prerequisite.title)…",
                    action: #selector(handlePrerequisiteAction(_:)),
                    keyEquivalent: ""
                )
                item.target = self
                item.representedObject = prerequisite.rawValue
                item.image = menuSymbolImage(prerequisite.symbolName)
                item.identifier = MenuBarItemIdentifier.prerequisite(prerequisite)
                menu.addItem(item)

            case let .alertNotice(summary):
                let item = NSMenuItem(
                    title: "提示：\(summary)",
                    action: #selector(handleAlertNoticeAction(_:)),
                    keyEquivalent: ""
                )
                item.target = self
                item.image = menuSymbolImage("exclamationmark.triangle")
                item.identifier = MenuBarItemIdentifier.alertNotice
                menu.addItem(item)
            }
        }

        menu.addItem(.separator())

        let configurationHeader = NSMenuItem.sectionHeader(title: presentation.configurationHeaderTitle)
        configurationHeaderItem = configurationHeader
        configurationHeader.identifier = MenuBarItemIdentifier.configurationHeader
        menu.addItem(configurationHeader)

        populateLanguageSubmenu(languageSubmenu)
        let languageRootItem = NSMenuItem(title: presentation.languageRootTitle, action: nil, keyEquivalent: "")
        languageRootItem.image = menuSymbolImage("globe")
        languageRootItem.identifier = MenuBarItemIdentifier.languageMenu
        languageRootItem.submenu = languageSubmenu
        languageMenuItem = languageRootItem
        menu.addItem(languageRootItem)

        updateModelSubmenu()
        updateSwitchAvailability()
        let modelRoot = NSMenuItem(title: presentation.modelRootTitle, action: nil, keyEquivalent: "")
        modelRoot.image = menuSymbolImage("sparkles")
        modelRoot.identifier = MenuBarItemIdentifier.modelMenu
        modelRoot.submenu = modelSubmenu
        modelMenuItem = modelRoot
        menu.addItem(modelRoot)

        populateMicrophoneSubmenu(microphoneSubmenu, with: presentation.microphoneOptions)
        let micRootItem = NSMenuItem(title: presentation.microphoneRootTitle, action: nil, keyEquivalent: "")
        micRootItem.image = menuSymbolImage("mic")
        micRootItem.identifier = MenuBarItemIdentifier.microphoneMenu
        micRootItem.submenu = microphoneSubmenu
        microphoneMenuItem = micRootItem
        renderedMicrophoneRootTitle = presentation.microphoneRootTitle
        menu.addItem(micRootItem)

        menu.addItem(.separator())

        let openSettingsItem = NSMenuItem(
            title: "打开 Sonlo…",
            action: #selector(handleOpenSettingsAction(_:)),
            keyEquivalent: ","
        )
        openSettingsItem.keyEquivalentModifierMask = [.command]
        openSettingsItem.target = self
        openSettingsItem.image = menuSymbolImage("gearshape")
        openSettingsItem.identifier = MenuBarItemIdentifier.openSettings
        menu.addItem(openSettingsItem)

        let checkForUpdatesItem = NSMenuItem(
            title: "检查更新…",
            action: #selector(handleCheckForUpdatesAction(_:)),
            keyEquivalent: ""
        )
        checkForUpdatesItem.target = self
        checkForUpdatesItem.image = menuSymbolImage("arrow.clockwise")
        checkForUpdatesItem.identifier = MenuBarItemIdentifier.checkForUpdates
        menu.addItem(checkForUpdatesItem)

        let quitItem = NSMenuItem(
            title: "退出 Sonlo",
            action: #selector(handleQuitAction(_:)),
            keyEquivalent: "q"
        )
        quitItem.keyEquivalentModifierMask = [.command]
        quitItem.target = self
        quitItem.identifier = MenuBarItemIdentifier.quit
        menu.addItem(quitItem)
    }

    private func updateModelSubmenu() {
        let enabled = TranslationModel.allCases.filter(model.enabledModels.contains)
        if enabled != renderedModels {
            renderedModels = enabled
            modelSubmenu.removeAllItems()
            for option in enabled {
                let item = modelSubmenu.addItem(
                    withTitle: option.title, action: #selector(selectModel(_:)), keyEquivalent: ""
                )
                item.target = self
                item.representedObject = option
            }
            if !enabled.isEmpty { modelSubmenu.addItem(.separator()) }
            let manage = modelSubmenu.addItem(
                withTitle: "管理模型…", action: #selector(manageModels), keyEquivalent: ""
            )
            manage.identifier = MenuBarItemIdentifier.manageModels
            manage.target = self
        }
        for item in modelSubmenu.items {
            guard let option = item.representedObject as? TranslationModel else { continue }
            item.state = model.defaultModel == option ? .on : .off
        }
    }

    private func updateSwitchAvailability() {
        for submenu in [modelSubmenu, languageSubmenu] {
            for item in submenu.items where item.representedObject != nil {
                item.isEnabled = !model.hotkeyHeld
            }
        }
    }

    @objc private func selectModel(_ sender: NSMenuItem) {
        guard let option = sender.representedObject as? TranslationModel else { return }
        model.setDefaultModel(option)
    }

    @objc private func manageModels() {
        handleOpenSettings(section: .apiKey)
    }

    private func populateMicrophoneSubmenu(_ submenu: NSMenu, with options: [MenuBarMicrophoneOption]) {
        submenu.removeAllItems()

        for option in options {
            let item = NSMenuItem(title: option.title, action: nil, keyEquivalent: "")
            item.state = option.isSelected ? .on : .off
            item.isEnabled = option.selectable && !model.isPTTPressed
            if option.selectable {
                item.target = self
                item.action = #selector(handleSelectMicrophone(_:))
                item.representedObject = option.uid
                if option.id.isEmpty { item.identifier = MenuBarItemIdentifier.microphoneSystemDefault }
            }
            submenu.addItem(item)
        }

        submenu.addItem(.separator())

        let refreshItem = NSMenuItem(
            title: "刷新设备列表",
            action: #selector(handleRefreshDevicesAction(_:)),
            keyEquivalent: ""
        )
        refreshItem.target = self
        refreshItem.identifier = MenuBarItemIdentifier.refreshDevices
        submenu.addItem(refreshItem)
        renderedMicrophoneOptions = options
    }

    private func updateLanguageSubmenuInPlace(using snapshot: MenuBarPresentation? = nil) {
        let target = model.targetLanguage
        let title = snapshot?.languageRootTitle ?? MenuBarPresentation.make(from: model).languageRootTitle
        guard renderedTargetLanguage != target || languageMenuItem?.title != title else { return }
        languageMenuItem?.title = title
        if let previous = renderedTargetLanguage,
           LanguageCatalog.quickMenuCodes.contains(previous),
           LanguageCatalog.quickMenuCodes.contains(target),
           !languageSubmenu.items.isEmpty
        {
            for item in languageSubmenu.items {
                guard let code = item.representedObject as? String else { continue }
                item.state = code == target ? .on : .off
            }
            renderedTargetLanguage = target
        } else {
            populateLanguageSubmenu(languageSubmenu)
        }
    }

    private func populateLanguageSubmenu(_ submenu: NSMenu) {
        renderedTargetLanguage = model.targetLanguage
        submenu.removeAllItems()

        for language in LanguageCatalog.quickMenuLanguages {
            let item = NSMenuItem(
                title: language.menuDisplayTitle,
                action: #selector(handleSelectTargetLanguage(_:)),
                keyEquivalent: ""
            )
            item.target = self
            item.representedObject = language.code
            item.state = (language.code == model.targetLanguage) ? .on : .off
            submenu.addItem(item)
        }

        if !LanguageCatalog.quickMenuCodes.contains(model.targetLanguage),
           let current = LanguageCatalog.language(for: model.targetLanguage)
        {
            submenu.addItem(.separator())
            let currentItem = NSMenuItem(
                title: current.menuDisplayTitle,
                action: #selector(handleSelectTargetLanguage(_:)),
                keyEquivalent: ""
            )
            currentItem.target = self
            currentItem.representedObject = current.code
            currentItem.state = .on
            submenu.addItem(currentItem)
        }

        submenu.addItem(.separator())

        let moreLanguagesItem = NSMenuItem(
            title: "更多语言…",
            action: #selector(handleMoreLanguagesAction(_:)),
            keyEquivalent: ""
        )
        moreLanguagesItem.target = self
        moreLanguagesItem.identifier = MenuBarItemIdentifier.moreLanguages
        submenu.addItem(moreLanguagesItem)
    }

    @objc private func handleOpenSettingsAction(_ sender: Any?) {
        handleOpenSettings(section: nil)
    }

    @objc private func handleToggleSessionAction(_ sender: Any?) {
        handlePrimaryStartOrStopAction()
    }

    @objc private func handleRestartSessionAction(_ sender: Any?) {
        model.restartSessionIfRunning()
        updateStatusIcon()
        if isMenuOpen {
            needsRebuildAfterMenuClose = true
        } else {
            rebuildMenu()
        }
    }

    @objc private func handlePrerequisiteAction(_ sender: NSMenuItem) {
        guard let rawValue = sender.representedObject as? String,
              let prerequisite = SetupPrerequisite(rawValue: rawValue)
        else {
            return
        }
        handleOpenSettings(section: prerequisite.targetSection)
    }

    @objc private func handleAlertNoticeAction(_ sender: Any?) {
        handleOpenSettings(section: nil)
    }

    @objc private func handleSelectMicrophone(_ sender: NSMenuItem) {
        guard sender.isEnabled else { return }
        if sender.identifier == MenuBarItemIdentifier.microphoneSystemDefault {
            model.selectMicrophone(uid: nil)
        } else if let uid = sender.representedObject as? String {
            model.selectMicrophone(uid: uid)
        }
        if isMenuOpen {
            needsRebuildAfterMenuClose = true
            updateMicrophoneSubmenuInPlace()
        } else {
            rebuildMenu()
        }
    }

    @objc private func handleRefreshDevicesAction(_ sender: Any?) {
        scheduleDeviceRefresh()
    }

    @objc private func handleSelectTargetLanguage(_ sender: NSMenuItem) {
        guard let code = sender.representedObject as? String else { return }
        model.setTargetLanguage(code)
        updateStatusIcon()
        if isMenuOpen {
            needsRebuildAfterMenuClose = true
            updateLanguageSubmenuInPlace()
        } else {
            rebuildMenu()
        }
    }

    @objc private func handleMoreLanguagesAction(_ sender: Any?) {
        handleOpenSettings(section: .general)
    }

    @objc private func handleCheckForUpdatesAction(_ sender: Any?) {
        handleCheckForUpdates()
    }

    @objc private func handleQuitAction(_ sender: Any?) {
        handleQuit()
    }
}
