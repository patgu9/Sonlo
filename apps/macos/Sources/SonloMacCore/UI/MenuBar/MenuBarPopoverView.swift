import SwiftUI

public struct MenuBarPopoverView: View {
    @Bindable private var model: AppModel
    private let onPrimaryAction: () -> Void
    private let onOpenSettings: (SettingsSection?) -> Void
    private let onQuit: () -> Void
    private let onClose: () -> Void

    public init(
        model: AppModel,
        onPrimaryAction: @escaping () -> Void,
        onOpenSettings: @escaping (SettingsSection?) -> Void,
        onQuit: @escaping () -> Void,
        onClose: @escaping () -> Void = {}
    ) {
        self.model = model
        self.onPrimaryAction = onPrimaryAction
        self.onOpenSettings = onOpenSettings
        self.onQuit = onQuit
        self.onClose = onClose
    }

    private var subtitleText: String {
        if model.isSessionRunning, let route = model.activeRouteSummary, !route.isEmpty {
            return route
        }
        if model.isSessionRunning {
            return "正在连接翻译服务…"
        }
        return "待机中，不占用麦克风"
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .center, spacing: 10) {
                StatusIndicatorDot(
                    color: SonloDesignTokens.statusColor(for: model.transportState),
                    isLive: model.transportState.isLiveSpeaking || model.isPTTPressed
                )

                VStack(alignment: .leading, spacing: 2) {
                    Text(model.statusLabel)
                        .font(.headline)
                        .lineLimit(1)
                    Text(subtitleText)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }

                Spacer(minLength: 8)

                Button(
                    model.isSessionRunning ? "停止会话" : "启动会话",
                    systemImage: model.isSessionRunning ? "stop.fill" : "play.fill",
                    action: onPrimaryAction
                )
                .buttonStyle(.borderedProminent)
                .tint(model.isSessionRunning ? .red : .accentColor)
                .controlSize(.regular)
            }

            InlineAlertBannerView(model: model)

            if !model.missingPrerequisites.isEmpty {
                ReadinessChecklistView(
                    prerequisites: model.missingPrerequisites,
                    onSelectSection: openSettingsSection
                )
            }

            if model.needsAudioOutputAdvisory {
                AudioOutputAdvisoryView(
                    onEnableMonitor: enableSpeakerMonitor,
                    onOpenAudioSettings: openAudioSettings
                )
            }

            Divider()

            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .trailing, spacing: 4) {
                    Picker("目标语言", selection: $model.targetLanguageBinding) {
                        ForEach(LanguageCatalog.quickMenuLanguages) { lang in
                            Text(lang.menuDisplayTitle).tag(lang.code)
                        }
                        if !LanguageCatalog.quickMenuCodes.contains(model.targetLanguage),
                           let current = LanguageCatalog.language(for: model.targetLanguage)
                        {
                            Divider()
                            Text(current.menuDisplayTitle).tag(current.code)
                        }
                    }

                    Button("更多语言…", action: openGeneralSettings)
                        .buttonStyle(.link)
                        .controlSize(.small)
                }

                LabeledContent("按住说话") {
                    KeycapChordView(
                        symbols: model.hotkeyPreset.keycapSymbols,
                        highlighted: model.isPTTPressed
                    )
                }
                .font(.callout)

                Toggle(isOn: $model.monitorSpeakersBinding) {
                    Text("扬声器监听")
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .toggleStyle(.switch)

                Toggle(isOn: $model.hideHUDWhenIdleBinding) {
                    Text("待机时隐藏悬浮窗")
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .toggleStyle(.switch)

                if model.needsSessionRestartForAudioChange {
                    HStack(spacing: 8) {
                        Text("音频设置已修改")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                        Spacer()
                        Button("重启会话以生效", action: restartSession)
                            .buttonStyle(.bordered)
                            .controlSize(.small)
                    }
                }
            }

            if model.transcript.hasContent {
                Divider()
                VStack(alignment: .leading, spacing: 4) {
                    if !model.transcript.inputText.isEmpty {
                        Text(model.transcript.inputText)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if !model.transcript.outputText.isEmpty {
                        Text(model.transcript.outputText)
                            .font(.callout)
                            .foregroundStyle(.primary)
                            .lineLimit(3)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            Divider()

            HStack {
                Button("设置…", systemImage: "gearshape", action: openDefaultSettings)
                    .buttonStyle(.borderless)
                    .controlSize(.regular)

                Spacer()

                Button("退出 Sonlo", action: onQuit)
                    .buttonStyle(.borderless)
                    .foregroundStyle(.secondary)
                    .controlSize(.regular)
            }
        }
        .padding(14)
        .frame(width: SonloDesignTokens.popoverWidth, alignment: .leading)
        .onExitCommand(perform: onClose)
    }

    private func openSettingsSection(_ section: SettingsSection) {
        onOpenSettings(section)
    }

    private func openDefaultSettings() {
        onOpenSettings(nil)
    }

    private func openGeneralSettings() {
        onOpenSettings(.general)
    }

    private func openAudioSettings() {
        onOpenSettings(.audio)
    }

    private func enableSpeakerMonitor() {
        model.setMonitorSpeakers(true)
    }

    private func restartSession() {
        model.restartSessionIfRunning()
    }
}
