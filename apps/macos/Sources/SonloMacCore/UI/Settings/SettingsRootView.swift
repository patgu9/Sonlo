import SwiftUI

public struct SettingsRootView: View {
    private let model: AppModel
    private let uiState: SettingsTransientState

    public init(model: AppModel, uiState: SettingsTransientState = SettingsTransientState()) {
        self.model = model
        self.uiState = uiState
    }

    public var body: some View {
        VStack(spacing: 0) {
            InlineAlertBannerView(model: model)
                .padding(.horizontal, 16)
                .padding(.top, hasActiveBanner ? 12 : 0)

            switch model.selectedSection {
            case .general:
                GeneralSettingsView(model: model)
            case .audio:
                AudioSettingsView(model: model)
            case .apiKey:
                APIKeySettingsView(model: model, uiState: uiState)
            }
        }
        .frame(
            minWidth: SonloDesignTokens.settingsMinWidth,
            minHeight: SonloDesignTokens.settingsMinHeight
        )
    }

    private var hasActiveBanner: Bool {
        !(model.lastErrorMessage ?? "").isEmpty
            || !(model.connectionDegradedMessage ?? "").isEmpty
            || !(model.lastNoticeMessage ?? "").isEmpty
    }
}
