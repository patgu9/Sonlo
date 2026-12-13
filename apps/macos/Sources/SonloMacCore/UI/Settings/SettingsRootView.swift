import SwiftUI

struct SettingsRootView: View {
    let model: AppModel
    let openAPIKeyWindow: (TranslationModel) -> Void
    @FocusState private var focusedSection: SettingsSection?

    var body: some View {
        HStack(spacing: 0) {
            sidebar
            Divider()
            VStack(alignment: .leading, spacing: 0) {
                Text(model.selectedSection.title)
                    .font(.system(size: 15, weight: .semibold))
                    .accessibilityAddTraits(.isHeader)
                    .padding(.horizontal, 20)
                    .frame(height: 52)

                InlineAlertBannerView(model: model)
                    .padding(.horizontal, 20)

                Group {
                    switch model.selectedSection {
                    case .general:
                        GeneralSettingsView(model: model)
                    case .audio:
                        AudioSettingsView(model: model)
                    case .apiKey:
                        APIKeySettingsView(model: model, openEditor: openAPIKeyWindow)
                    }
                }
                .formStyle(.grouped)
                .toggleStyle(.switch)
                .scrollContentBackground(.hidden)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(Color(nsColor: .windowBackgroundColor))
        }
        .frame(
            minWidth: SonloDesignTokens.settingsMinWidth,
            minHeight: SonloDesignTokens.settingsMinHeight
        )
        .ignoresSafeArea(.container, edges: .top)
    }

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(SettingsSection.allCases) { section in
                let selected = model.selectedSection == section
                Button {
                    model.selectedSection = section
                    focusedSection = section
                } label: {
                    HStack(spacing: 9) {
                        Image(systemName: section.symbolName)
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(.white)
                            .frame(width: 22, height: 22)
                            .background(iconColor(section).gradient, in: RoundedRectangle(cornerRadius: 6))
                            .accessibilityHidden(true)
                        Text(section.title)
                        Spacer()
                    }
                    .padding(.horizontal, 7)
                    .frame(height: 36)
                    .background(.primary.opacity(selected ? 0.09 : 0), in: RoundedRectangle(cornerRadius: 10))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .focused($focusedSection, equals: section)
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
            Spacer()
            Label("Sonlo", systemImage: "waveform.circle.fill")
                .font(.headline)
                .foregroundStyle(.secondary)
                .padding(8)
        }
        .padding(.horizontal, 10)
        .padding(.top, 52)
        .padding(.bottom, 10)
        .frame(width: SonloDesignTokens.sidebarWidth)
        .background(.regularMaterial)
    }

    private func iconColor(_ section: SettingsSection) -> Color {
        switch section {
        case .general: .gray
        case .audio: .blue
        case .apiKey: .indigo
        }
    }
}
