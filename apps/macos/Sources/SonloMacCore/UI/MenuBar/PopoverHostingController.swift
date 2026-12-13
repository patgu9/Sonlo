import AppKit
import SwiftUI

final class PopoverHostingController<Content: View>: NSHostingController<Content> {
    private let onCancel: @MainActor () -> Void

    init(rootView: Content, onCancel: @escaping @MainActor () -> Void) {
        self.onCancel = onCancel
        super.init(rootView: rootView)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is unavailable")
    }

    override func cancelOperation(_ sender: Any?) {
        onCancel()
    }
}
