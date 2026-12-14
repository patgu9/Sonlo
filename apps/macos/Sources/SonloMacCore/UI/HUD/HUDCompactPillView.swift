import SwiftUI

struct HUDCompactPillView: View {
    let model: AppModel

    var compactTitle: String {
        if let message = model.deviceMessage { return message }
        if let prompt = model.mutePrompt { return prompt }
        switch model.transportState {
        case .connecting:
            return model.statusLabel
        case .passthroughIdle:
            return "按住发送原声 · \(model.hotkeyBinding.compactHint)"
        default:
            return "按住 \(model.hotkeyBinding.compactHint) 说话"
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                StatusIndicatorDot(
                    color: model.deviceAvailable ? SonloDesignTokens.statusColor(for: model.transportState) : .orange,
                    isLive: false
                )

                Text(compactTitle)
                    .font(.footnote.bold())
                    .foregroundStyle(.primary)
                    .lineLimit(model.deviceMessage == nil ? 1 : 2)
                    .fixedSize(horizontal: false, vertical: true)

                if let language = model.hudLanguage {
                    Text(language)
                        .font(.footnote.monospaced().bold())
                        .foregroundStyle(Color.accentColor)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 1)
                        .background(Color.accentColor.opacity(0.14), in: Capsule())
                }
            }

            if let degraded = model.connectionDegradedMessage, !degraded.isEmpty {
                Label(degraded, systemImage: "wifi.exclamationmark")
                    .font(.footnote)
                    .foregroundStyle(.orange)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 7)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: SonloDesignTokens.hudLiveContentWidth, alignment: .leading)
        .floatingSurface(
            in: RoundedRectangle(cornerRadius: SonloDesignTokens.hudCompactCornerRadius),
            isHighlighted: false
        )
    }
}
