import SwiftUI

struct ReadinessChecklistView: View {
    let prerequisites: [SetupPrerequisite]
    let onSelectSection: (SettingsSection) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("启动前需完成")
                .font(.footnote.bold())
                .foregroundStyle(.secondary)

            ForEach(prerequisites) { item in
                HStack(spacing: 8) {
                    Image(systemName: item.symbolName)
                        .font(.callout)
                        .foregroundStyle(.orange)
                        .frame(width: 18)
                        .accessibilityHidden(true)

                    Text(item.title)
                        .font(.callout)
                        .foregroundStyle(.primary)

                    Spacer()

                    Button(item.actionLabel) {
                        selectSection(for: item)
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                }
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .background(
            Color.orange.opacity(0.09),
            in: .rect(cornerRadius: SonloDesignTokens.bannerCornerRadius)
        )
    }

    private func selectSection(for item: SetupPrerequisite) {
        onSelectSection(item.targetSection)
    }
}
