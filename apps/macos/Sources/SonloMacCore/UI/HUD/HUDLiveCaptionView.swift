import SwiftUI

struct HUDLiveCaptionView: View {
    let model: AppModel

    private var statusColor: Color {
        SonloDesignTokens.statusColor(for: model.transportState)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                StatusIndicatorDot(
                    color: statusColor,
                    isLive: model.transportState.isLiveSpeaking || model.isPTTPressed
                )

                Image(systemName: model.transportState.isLiveSpeaking ? "waveform.badge.mic" : "waveform")
                    .font(.subheadline.bold())
                    .foregroundStyle(statusColor)
                    .accessibilityHidden(true)

                Text(model.statusLabel)
                    .font(.subheadline.bold())
                    .foregroundStyle(.primary)
                    .lineLimit(1)

                Spacer(minLength: 8)

                if let language = model.hudLanguage {
                    Text(language)
                        .font(.footnote.monospaced().bold())
                        .foregroundStyle(Color.accentColor)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Color.accentColor.opacity(0.14), in: Capsule())
                }
            }

            if model.transportState == .passthroughLive {
                Text("对方听到的是你的原声，松键即静音。")
                    .font(.callout)
                    .foregroundStyle(.orange)
            } else if model.transcript.hasContent {
                VStack(alignment: .leading, spacing: 4) {
                    if !model.transcript.inputText.isEmpty {
                        Text(model.transcript.inputText)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if !model.transcript.outputText.isEmpty {
                        Text(model.transcript.outputText)
                            .font(.body)
                            .foregroundStyle(.primary)
                            .lineLimit(3)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                Text("正在聆听，松开 \(model.hotkeyBinding.compactHint) 结束本轮说话…")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let degraded = model.connectionDegradedMessage, !degraded.isEmpty {
                Label(degraded, systemImage: "wifi.exclamationmark")
                    .font(.footnote)
                    .foregroundStyle(.orange)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .frame(width: SonloDesignTokens.hudLiveContentWidth, alignment: .leading)
        .fixedSize(horizontal: false, vertical: true)
        .floatingSurface(
            in: RoundedRectangle(cornerRadius: SonloDesignTokens.hudExpandedCornerRadius),
            isHighlighted: model.transportState.isLiveSpeaking || model.isPTTPressed
        )
    }
}
