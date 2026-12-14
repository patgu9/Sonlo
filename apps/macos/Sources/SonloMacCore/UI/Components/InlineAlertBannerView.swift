import SwiftUI

struct InlineAlertBannerView: View {
    let model: AppModel

    var activeBanner: (text: String, icon: String, tint: Color, dismissible: Bool)? {
        if let error = model.lastErrorMessage, !error.isEmpty {
            return (error, "exclamationmark.triangle.fill", .red, true)
        }
        if let degraded = model.connectionDegradedMessage, !degraded.isEmpty {
            return (degraded, "wifi.exclamationmark", .orange, false)
        }
        if let message = model.deviceMessage {
            return model.deviceAvailable
                ? (message, "checkmark.circle.fill", .green, true)
                : (message, "exclamationmark.triangle.fill", .orange, false)
        }
        if let notice = model.lastNoticeMessage, !notice.isEmpty {
            return (notice, "checkmark.circle.fill", .green, true)
        }
        return nil
    }

    var body: some View {
        if let banner = activeBanner {
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: banner.icon)
                    .font(.callout.bold())
                    .foregroundStyle(banner.tint)
                    .accessibilityHidden(true)

                Text(banner.text)
                    .font(.footnote)
                    .foregroundStyle(.primary)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)

                if banner.dismissible {
                    Button("关闭提示", systemImage: "xmark", action: dismissBanner)
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .controlSize(.small)
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .background(
                banner.tint.opacity(0.12),
                in: .rect(cornerRadius: SonloDesignTokens.bannerCornerRadius)
            )
            .overlay {
                RoundedRectangle(cornerRadius: SonloDesignTokens.bannerCornerRadius)
                    .strokeBorder(banner.tint.opacity(0.24), lineWidth: 0.75)
            }
        }
    }

    private func dismissBanner() {
        model.clearBannerMessages()
    }
}
