import SwiftUI

enum SonloDesignTokens {
    static let popoverWidth: CGFloat = 320
    static let settingsDefaultWidth: CGFloat = 540
    static let settingsDefaultHeight: CGFloat = 460
    static let settingsMinWidth: CGFloat = 500
    static let settingsMinHeight: CGFloat = 440

    static let hudMaxWidth: CGFloat = 420
    static let hudLiveContentWidth: CGFloat = 396
    static let hudCompactCornerRadius: CGFloat = 20
    static let hudExpandedCornerRadius: CGFloat = 16
    static let bannerCornerRadius: CGFloat = 10
    static let keycapCornerRadius: CGFloat = 6

    static let statusDotSize: CGFloat = 8
    static let statusHaloSize: CGFloat = 14

    static func statusColor(for state: TransportState) -> Color {
        switch state {
        case .disconnected:
            return .secondary
        case .connecting:
            return .orange
        case .ready, .passthroughIdle:
            return .accentColor
        case .translating, .tail, .passthroughLive:
            return .green
        }
    }
}
