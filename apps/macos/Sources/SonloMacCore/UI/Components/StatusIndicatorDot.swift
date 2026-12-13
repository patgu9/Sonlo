import SwiftUI

struct StatusIndicatorDot: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    let color: Color
    let isLive: Bool

    var body: some View {
        ZStack {
            if isLive {
                Circle()
                    .fill(color.opacity(0.24))
                    .frame(
                        width: SonloDesignTokens.statusHaloSize,
                        height: SonloDesignTokens.statusHaloSize
                    )
                    .scaleEffect(isLive ? 1.0 : 0.7)
            }

            Circle()
                .fill(color)
                .frame(
                    width: SonloDesignTokens.statusDotSize,
                    height: SonloDesignTokens.statusDotSize
                )
        }
        .frame(
            width: SonloDesignTokens.statusHaloSize,
            height: SonloDesignTokens.statusHaloSize
        )
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.2), value: isLive)
        .accessibilityHidden(true)
    }
}
