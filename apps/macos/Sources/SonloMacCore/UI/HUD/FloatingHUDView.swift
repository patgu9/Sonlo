import SwiftUI

public struct FloatingHUDView: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private let model: AppModel

    public init(model: AppModel) {
        self.model = model
    }

    public var body: some View {
        Group {
            switch model.hudPresentationMode {
            case .liveCaption:
                HUDLiveCaptionView(model: model)
            case .compactPill:
                HUDCompactPillView(model: model)
            case .hidden:
                EmptyView()
            }
        }
        .padding(4)
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.18), value: model.hudPresentationMode)
    }
}
