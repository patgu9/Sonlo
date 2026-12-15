import AppKit
import Foundation
import Observation
import SwiftUI

@MainActor
public final class FloatingHUDController: NSObject, NSWindowDelegate {
    private let model: AppModel
    private var hostingView: NSHostingView<FloatingHUDView>?
    private var hasPositionedPanel = false
    private var anchorBottomCenter: NSPoint?
    private var isProgrammaticallyMoving = false

    public private(set) var panel: NSPanel?

    public init(model: AppModel) {
        self.model = model
        super.init()
        startObserving()
    }

    private func startObserving() {
        withObservationTracking {
            _ = model.hudPresentationMode
            _ = model.statusLabel
            _ = model.deviceMessage
            _ = model.transportState
            _ = model.hudLanguage
            _ = model.hotkeyBinding
            _ = model.transcript
            _ = model.connectionDegradedMessage
            _ = model.isPTTPressed
        } onChange: { [weak self] in
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.syncVisibility()
                self.startObserving()
            }
        }
    }

    public func syncVisibility() {
        if model.shouldShowHUD {
            let hudPanel = ensurePanel()
            updatePanelLayout(hudPanel)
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

        let host = NSHostingView(rootView: FloatingHUDView(model: model))
        self.hostingView = host

        let created = NonActivatingHUDPanel(
            contentRect: NSRect(x: 0, y: 0, width: 240, height: 36),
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
        created.delegate = self
        created.contentView = host

        self.panel = created
        return created
    }

    private func updatePanelLayout(_ panel: NSPanel) {
        guard let hostingView else { return }
        hostingView.invalidateIntrinsicContentSize()
        hostingView.needsLayout = true
        hostingView.layoutSubtreeIfNeeded()

        let fitting = hostingView.fittingSize
        let width = min(max(ceil(fitting.width), 140), SonloDesignTokens.hudMaxWidth)
        let height = max(ceil(fitting.height), 28)

        if !hasPositionedPanel {
            if let screen = NSScreen.main ?? NSScreen.screens.first {
                let visibleFrame = screen.visibleFrame
                anchorBottomCenter = NSPoint(x: visibleFrame.midX, y: visibleFrame.minY + 42)
            } else {
                anchorBottomCenter = NSPoint(x: 400, y: 42)
            }
            hasPositionedPanel = true
        }

        let anchor = anchorBottomCenter ?? NSPoint(x: panel.frame.midX, y: panel.frame.minY)
        let frame = NSRect(
            x: round(anchor.x - (width / 2)),
            y: round(anchor.y),
            width: width,
            height: height
        )

        isProgrammaticallyMoving = true
        panel.setFrame(frame, display: true)
        isProgrammaticallyMoving = false
    }

    public func windowDidMove(_ notification: Notification) {
        guard !isProgrammaticallyMoving, let panel else { return }
        anchorBottomCenter = NSPoint(x: panel.frame.midX, y: panel.frame.minY)
    }
}
