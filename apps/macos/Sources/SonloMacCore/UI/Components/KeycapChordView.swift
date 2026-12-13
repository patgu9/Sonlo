import SwiftUI

struct KeycapChordView: View {
    let symbols: [String]
    let highlighted: Bool

    private var tokens: [KeycapToken] {
        KeycapToken.tokens(from: symbols)
    }

    var body: some View {
        HStack(spacing: 4) {
            ForEach(tokens) { token in
                KeycapBadgeView(label: token.symbol, highlighted: highlighted)
                if !token.isLast {
                    Text("+")
                        .font(.footnote)
                        .foregroundStyle(.tertiary)
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(symbols.joined(separator: " 加 "))
    }
}
