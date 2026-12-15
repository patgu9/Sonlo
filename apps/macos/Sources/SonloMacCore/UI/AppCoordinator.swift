import AppKit
import Foundation

@MainActor
public final class AppCoordinator: NSObject, NSApplicationDelegate {
    var meetingMonitor = MeetingCandidateMonitor()
    private var meetingEntry: UInt64 = 0
    private(set) var meetingPanel: NSPanel?
    public let model: AppModel
    public let settingsWindowController: SettingsWindowController
    public let menuBarController: MenuBarController
    public let hudController: FloatingHUDController
    public private(set) var mainMenu: NSMenu?

    private let lifecycleMonitor: any SystemLifecycleMonitoring
    private let terminateApplication: @MainActor () -> Void
    private let installStatusItemOnLaunch: Bool

    public init(
        model: AppModel,
        lifecycleMonitor: any SystemLifecycleMonitoring = SystemLifecycleMonitor(),
        activateApplication: @escaping @MainActor () -> Void = {
            NSApp.activate(ignoringOtherApps: true)
        },
        onCheckForUpdates: (@MainActor () -> Void)? = nil,
        terminateApplication: @escaping @MainActor () -> Void = {
            NSApp.terminate(nil)
        },
        installStatusItemOnLaunch: Bool = true
    ) {
        self.model = model
        self.lifecycleMonitor = lifecycleMonitor
        self.terminateApplication = terminateApplication
        self.installStatusItemOnLaunch = installStatusItemOnLaunch

        let settingsController = SettingsWindowController(
            model: model,
            activateApplication: activateApplication
        )
        self.settingsWindowController = settingsController
        self.hudController = FloatingHUDController(model: model)
        self.menuBarController = MenuBarController(
            model: model,
            onOpenSettingsSection: { [weak settingsController] section in
                _ = settingsController?.openSettings(section: section)
            },
            onCheckForUpdates: onCheckForUpdates,
            onQuit: terminateApplication,
            activateApplication: activateApplication
        )
        super.init()
        model.onMeetingPromptChange = { [weak self] id in
            self?.showMeetingPrompt(id)
        }
    }

    private func updateMeetingObservation(_ enabled: Bool) {
        guard enabled else {
            meetingMonitor.stop()
            return
        }
        meetingMonitor.start { [weak self] state in
            guard let self else { return }
            switch state {
            case .candidate:
                meetingEntry += 1
                model.handleMeetingEvent(.entered(meetingEntry))
            case .inactive, .unknown:
                model.handleMeetingEvent(.left(meetingEntry))
            }
        }
    }

    private func stopMeetingObservation() {
        model.onMeetingPromptEnabledChange = nil
        meetingMonitor.stop()
    }

    private func showMeetingPrompt(_ id: UInt64?) {
        meetingPanel?.orderOut(nil)
        meetingPanel = nil
        guard let id else { return }
        let panel = MeetingPromptPanel(
            onIgnore: { [weak model] in model?.ignoreMeeting(id) },
            onStart: { [weak self] in
                guard let self, let section = model.confirmMeeting(id) else { return }
                openSettings(section: section)
            }
        )
        meetingPanel = panel
        panel.center()
        panel.orderFrontRegardless()
    }

    @discardableResult
    public func openSettings(section: SettingsSection? = nil) -> NSWindow {
        menuBarController.dismissMenu()
        return settingsWindowController.openSettings(section: section)
    }

    @discardableResult
    public func installMainMenu(on application: NSApplication = .shared) -> NSMenu {
        let rootMenu = buildMainMenu()
        self.mainMenu = rootMenu
        application.mainMenu = rootMenu
        if let windowSubmenu = rootMenu.items.last?.submenu {
            application.windowsMenu = windowSubmenu
        }
        return rootMenu
    }

    private func buildMainMenu() -> NSMenu {
        let rootMenu = NSMenu()

        let appMenuItem = NSMenuItem()
        let appMenu = NSMenu(title: "Sonlo")
        let settingsItem = NSMenuItem(
            title: "设置…",
            action: #selector(handleOpenSettingsMenuItem(_:)),
            keyEquivalent: ","
        )
        settingsItem.keyEquivalentModifierMask = [.command]
        settingsItem.target = self
        appMenu.addItem(settingsItem)

        appMenu.addItem(.separator())

        let quitItem = NSMenuItem(
            title: "退出 Sonlo",
            action: #selector(handleQuitMenuItem(_:)),
            keyEquivalent: "q"
        )
        quitItem.keyEquivalentModifierMask = [.command]
        quitItem.target = self
        appMenu.addItem(quitItem)

        appMenuItem.submenu = appMenu
        rootMenu.addItem(appMenuItem)

        let editMenuItem = NSMenuItem(title: "编辑", action: nil, keyEquivalent: "")
        let editMenu = NSMenu(title: "编辑")

        let undoItem = NSMenuItem(title: "撤销", action: Selector(("undo:")), keyEquivalent: "z")
        undoItem.keyEquivalentModifierMask = [.command]
        editMenu.addItem(undoItem)

        let redoItem = NSMenuItem(title: "重做", action: Selector(("redo:")), keyEquivalent: "Z")
        redoItem.keyEquivalentModifierMask = [.command, .shift]
        editMenu.addItem(redoItem)

        editMenu.addItem(.separator())

        let cutItem = NSMenuItem(title: "剪切", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        cutItem.keyEquivalentModifierMask = [.command]
        editMenu.addItem(cutItem)

        let copyItem = NSMenuItem(title: "拷贝", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        copyItem.keyEquivalentModifierMask = [.command]
        editMenu.addItem(copyItem)

        let pasteItem = NSMenuItem(title: "粘贴", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        pasteItem.keyEquivalentModifierMask = [.command]
        editMenu.addItem(pasteItem)

        let deleteItem = NSMenuItem(title: "删除", action: #selector(NSText.delete(_:)), keyEquivalent: "")
        editMenu.addItem(deleteItem)

        let selectAllItem = NSMenuItem(title: "全选", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        selectAllItem.keyEquivalentModifierMask = [.command]
        editMenu.addItem(selectAllItem)

        editMenuItem.submenu = editMenu
        rootMenu.addItem(editMenuItem)

        let windowMenuItem = NSMenuItem(title: "窗口", action: nil, keyEquivalent: "")
        let windowMenu = NSMenu(title: "窗口")

        let closeWindowItem = NSMenuItem(
            title: "关闭窗口",
            action: #selector(NSWindow.performClose(_:)),
            keyEquivalent: "w"
        )
        closeWindowItem.keyEquivalentModifierMask = [.command]
        windowMenu.addItem(closeWindowItem)

        let minimizeItem = NSMenuItem(
            title: "最小化",
            action: #selector(NSWindow.performMiniaturize(_:)),
            keyEquivalent: "m"
        )
        minimizeItem.keyEquivalentModifierMask = [.command]
        windowMenu.addItem(minimizeItem)

        windowMenuItem.submenu = windowMenu
        rootMenu.addItem(windowMenuItem)

        return rootMenu
    }

    @objc private func handleOpenSettingsMenuItem(_ sender: Any?) {
        _ = openSettings()
    }

    @objc private func handleQuitMenuItem(_ sender: Any?) {
        stopMeetingObservation()
        model.handleSystemSafetyEvent(.appWillTerminate)
        terminateApplication()
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        let app = (notification.object as? NSApplication) ?? NSApplication.shared
        _ = installMainMenu(on: app)
        if installStatusItemOnLaunch {
            menuBarController.installStatusItem()
        }
        model.onMeetingPromptEnabledChange = { [weak self] enabled in
            self?.updateMeetingObservation(enabled)
        }
        updateMeetingObservation(model.meetingPromptEnabled)
        lifecycleMonitor.start { [weak self] event in
            if event == .appWillTerminate { self?.stopMeetingObservation() }
            self?.model.handleSystemSafetyEvent(event)
        }
    }

    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        _ = openSettings()
        return true
    }

    public func applicationWillTerminate(_ notification: Notification) {
        stopMeetingObservation()
        menuBarController.dismissMenu()
        model.handleSystemSafetyEvent(.appWillTerminate)
        lifecycleMonitor.stop()
        hudController.hide()
    }
}
