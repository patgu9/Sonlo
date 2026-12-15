import Combine
import SwiftUI

struct SettingsRootView: View {
    let model: AppModel
    var sidebarFocusRequest = PassthroughSubject<SettingsSection?, Never>()
    let openAPIKeyWindow: (TranslationModel) -> Void
    @FocusState private var focusedSection: SettingsSection?

    var body: some View {
        HStack(spacing: 0) {
            sidebar
            Divider()
            VStack(alignment: .leading, spacing: 0) {
                Text(model.selectedSection.title)
                    .font(.headline)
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
                    case .voice:
                        VoiceSettingsView(model: model)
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
                    .modifier(SidebarRowFocus(section: section))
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
        .onReceive(sidebarFocusRequest) { section in
            focusedSection = section
        }
        .onChange(of: model.selectedSection, initial: true) { _, section in
            focusedSection = section
        }
    }

    private func iconColor(_ section: SettingsSection) -> Color {
        switch section {
        case .general: .gray
        case .audio: .blue
        case .apiKey: .indigo
        case .voice: .purple
        }
    }
}

private struct SidebarRowFocus: ViewModifier {
    @Environment(\.isFocused) private var isFocused
    let section: SettingsSection

    func body(content: Content) -> some View {
        content.preference(key: SettingsFocusedRows.self, value: isFocused ? [section] : [])
    }
}

struct SettingsFocusedRows: PreferenceKey {
    static var defaultValue: [SettingsSection] { [] }

    static func reduce(value: inout [SettingsSection], nextValue: () -> [SettingsSection]) {
        value.append(contentsOf: nextValue())
    }
}

struct SettingsControlBounds: PreferenceKey {
    static var defaultValue: [String: Anchor<CGRect>] { [:] }

    static func reduce(value: inout [String: Anchor<CGRect>], nextValue: () -> [String: Anchor<CGRect>]) {
        value.merge(nextValue(), uniquingKeysWith: { _, next in next })
    }
}

extension View {
    func settingsControlLabel(_ label: String) -> some View {
        accessibilityLabel(Text(label))
            .anchorPreference(key: SettingsControlBounds.self, value: .bounds) { [label: $0] }
    }
}
