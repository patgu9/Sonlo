import SwiftUI

struct KeycapBadgeView: View {
    let label: String
    let highlighted: Bool

    var body: some View {
        Text(label)
            .font(.footnote.bold())
            .fontDesign(.rounded)
            .foregroundStyle(highlighted ? Color.white : Color.primary)
            .padding(.horizontal, label.count > 2 ? 8 : 6)
            .padding(.vertical, 3)
            .background {
                if highlighted {
                    RoundedRectangle(cornerRadius: SonloDesignTokens.keycapCornerRadius)
                        .fill(Color.green)
                } else {
                    RoundedRectangle(cornerRadius: SonloDesignTokens.keycapCornerRadius)
                        .fill(.quaternary)
                }
            }
            .overlay {
                RoundedRectangle(cornerRadius: SonloDesignTokens.keycapCornerRadius)
                    .strokeBorder(
                        highlighted ? Color.green : Color.primary.opacity(0.16),
                        lineWidth: 0.75
                    )
            }
    }
}
