import AppKit

final class MeetingPromptPanel: NSPanel {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    init(onIgnore: @escaping () -> Void, onStart: @escaping () -> Void) {
        super.init(contentRect: .zero, styleMask: [.nonactivatingPanel, .titled, .fullSizeContentView],
                   backing: .buffered, defer: false)
        titleVisibility = .hidden
        titlebarAppearsTransparent = true
        hidesOnDeactivate = false
        level = .floating
        collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]

        let heading = NSTextField(labelWithString: "已进入会议，要开启翻译吗？")
        heading.font = .boldSystemFont(ofSize: 15)
        let hint = NSTextField(labelWithString: "翻译就绪后，请重新按住说话快捷键。")
        hint.textColor = .secondaryLabelColor
        let actions = NSStackView(views: [
            MeetingButton("忽略", perform: onIgnore),
            MeetingButton("开启翻译", perform: onStart),
        ])
        let stack = NSStackView(views: [heading, hint, actions])
        stack.orientation = .vertical
        stack.spacing = 12
        stack.edgeInsets = NSEdgeInsets(top: 24, left: 24, bottom: 18, right: 24)
        contentView = stack
        setContentSize(stack.fittingSize)
        stack.layoutSubtreeIfNeeded()
    }
}

private final class MeetingButton: NSButton {
    private let performAction: () -> Void

    init(_ title: String, perform: @escaping () -> Void) {
        performAction = perform
        super.init(frame: .zero)
        self.title = title
        bezelStyle = .rounded
        target = self
        action = #selector(clicked)
    }

    required init?(coder: NSCoder) { nil }

    @objc private func clicked() { performAction() }
}
