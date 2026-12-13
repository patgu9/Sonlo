import SwiftUI

struct AudioOutputAdvisoryView: View {
    let onEnableMonitor: () -> Void
    let onOpenAudioSettings: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Label("未检测到 Sonlo 虚拟麦克风，当前翻译音频暂无输出通道。", systemImage: "speaker.slash")
                .font(.footnote)
                .foregroundStyle(.orange)
                .fixedSize(horizontal: false, vertical: true)

            HStack(spacing: 8) {
                Button("开启扬声器监听", action: onEnableMonitor)
                    .buttonStyle(.bordered)
                    .controlSize(.small)

                Button("音频设置", action: onOpenAudioSettings)
                    .buttonStyle(.link)
                    .controlSize(.small)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            Color.orange.opacity(0.09),
            in: .rect(cornerRadius: SonloDesignTokens.bannerCornerRadius)
        )
    }
}
