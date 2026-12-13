import AppKit
import Combine
import Foundation
import SwiftUI

private final class NonActivatingHUDPanel: NSPanel {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
}

@MainActor
public final class FloatingHUDController: NSObject {
    private let model: AppModel
    private var cancellables: Set<AnyCancellable> = []

    public private(set) var panel: NSPanel?

    public init(model: AppModel) {
        self.model = model
        super.init()
        bindModel()
    }

    private func bindModel() {
        Publishers.CombineLatest4(
            model.$isSessionRunning,
            model.$transportState,
            model.$transcript,
            model.$isPTTPressed
        )
        .receive(on: RunLoop.main)
        .sink { [weak self] _, _, _, _ in
            self?.syncVisibility()
        }
        .store(in: &cancellables)
    }

    public func syncVisibility() {
        if model.shouldShowHUD {
            let hudPanel = ensurePanel()
            positionPanelIfNeeded(hudPanel)
            hudPanel.orderFrontRegardless()
        } else {
            hide()
        }
    }

    public func hide() {
        panel?.orderOut(nil)
    }

    private func ensurePanel() -> NSPanel {
        if let existing = panel {
            return existing
        }

        let hostingView = NSHostingView(rootView: FloatingHUDView(model: model))
        let created = NonActivatingHUDPanel(
            contentRect: NSRect(x: 0, y: 0, width: 380, height: 112),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        created.isFloatingPanel = true
        created.level = .floating
        created.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        created.isOpaque = false
        created.backgroundColor = .clear
        created.hasShadow = true
        created.isMovableByWindowBackground = true
        created.isReleasedWhenClosed = false
        created.hidesOnDeactivate = false
        created.contentView = hostingView

        self.panel = created
        return created
    }

    private func positionPanelIfNeeded(_ panel: NSPanel) {
        guard !panel.isVisible else { return }
        guard let screen = NSScreen.main ?? NSScreen.screens.first else { return }
        let visibleFrame = screen.visibleFrame
        let size = panel.frame.size
        let originX = visibleFrame.midX - (size.width / 2)
        let originY = visibleFrame.minY + 42
        panel.setFrameOrigin(NSPoint(x: originX, y: originY))
    }
}
