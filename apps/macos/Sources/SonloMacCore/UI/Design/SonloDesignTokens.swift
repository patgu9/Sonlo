import SwiftUI

enum SonloDesignTokens {
    static let settingsDefaultWidth: CGFloat = 820
    static let settingsDefaultHeight: CGFloat = 600
    static let settingsMinWidth: CGFloat = 700
    static let settingsMinHeight: CGFloat = 460
    static let sidebarWidth: CGFloat = 198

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
