import SwiftUI

// MARK: - Shared Design Tokens & Reusable Chrome

private enum SonloPalette {
    static let accent = Color(red: 0.22, green: 0.49, blue: 0.96)
    static let liveGreen = Color(red: 0.16, green: 0.74, blue: 0.44)
    static let warnAmber = Color(red: 0.93, green: 0.62, blue: 0.14)
    static let errorRed = Color(red: 0.90, green: 0.28, blue: 0.28)

    static func statusColor(for state: TransportState) -> Color {
        switch state {
        case .disconnected:
            return .secondary
        case .connecting:
            return warnAmber
        case .ready, .passthroughIdle:
            return accent
        case .translating, .tail, .passthroughLive:
            return liveGreen
        }
    }
}

private struct SettingsCard<Content: View>: View {
    let title: String?
    let subtitle: String?
    @ViewBuilder let content: Content

    init(
        title: String? = nil,
        subtitle: String? = nil,
        @ViewBuilder content: () -> Content
    ) {
        self.title = title
        self.subtitle = subtitle
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if title != nil || subtitle != nil {
                VStack(alignment: .leading, spacing: 3) {
                    if let title {
                        Text(title)
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(.primary)
                    }
                    if let subtitle {
                        Text(subtitle)
                            .font(.system(size: 12))
                            .foregroundStyle(.secondary)
                    }
                }
            }

            VStack(spacing: 0) {
                content
            }
            .background(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .fill(Color(nsColor: .controlBackgroundColor).opacity(0.85))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(Color.primary.opacity(0.08), lineWidth: 1)
            )
        }
    }
}

private struct SettingsRow<Accessory: View>: View {
    let icon: String
    let iconColor: Color
    let title: String
    let subtitle: String?
    @ViewBuilder let accessory: Accessory

    init(
        icon: String,
        iconColor: Color = SonloPalette.accent,
        title: String,
        subtitle: String? = nil,
        @ViewBuilder accessory: () -> Accessory
    ) {
        self.icon = icon
        self.iconColor = iconColor
        self.title = title
        self.subtitle = subtitle
        self.accessory = accessory()
    }

    var body: some View {
        HStack(alignment: .center, spacing: 12) {
            ZStack {
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .fill(iconColor.opacity(0.14))
                    .frame(width: 30, height: 30)
                Image(systemName: icon)
                    .font(.system(size: 13.5, weight: .semibold))
                    .foregroundStyle(iconColor)
            }

            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.system(size: 13.5, weight: .medium))
                    .foregroundStyle(.primary)
                if let subtitle, !subtitle.isEmpty {
                    Text(subtitle)
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            Spacer(minLength: 12)

            accessory
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 11)
    }
}

private struct StatusPill: View {
    let text: String
    let color: Color

    var body: some View {
        HStack(spacing: 5) {
            Circle()
                .fill(color)
                .frame(width: 6.5, height: 6.5)
            Text(text)
                .font(.system(size: 11.5, weight: .medium))
                .foregroundStyle(color)
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 4)
        .background(
            Capsule(style: .continuous)
                .fill(color.opacity(0.12))
        )
        .overlay(
            Capsule(style: .continuous)
                .strokeBorder(color.opacity(0.24), lineWidth: 0.75)
        )
    }
}

private struct KeycapBadge: View {
    let label: String
    let highlighted: Bool

    var body: some View {
        Text(label)
            .font(.system(size: 12.5, weight: .semibold, design: .rounded))
            .foregroundStyle(highlighted ? Color.white : Color.primary)
            .padding(.horizontal, label.count > 2 ? 12 : 9)
            .padding(.vertical, 5.5)
            .background(
                RoundedRectangle(cornerRadius: 7, style: .continuous)
                    .fill(
                        highlighted
                            ? AnyShapeStyle(SonloPalette.liveGreen)
                            : AnyShapeStyle(
                                LinearGradient(
                                    colors: [
                                        Color(nsColor: .controlColor).opacity(0.95),
                                        Color(nsColor: .windowBackgroundColor).opacity(0.95),
                                    ],
                                    startPoint: .top,
                                    endPoint: .bottom
                                )
                            )
                    )
            )
            .overlay(
                RoundedRectangle(cornerRadius: 7, style: .continuous)
                    .strokeBorder(
                        highlighted ? SonloPalette.liveGreen : Color.primary.opacity(0.18),
                        lineWidth: 1
                    )
            )
            .shadow(color: Color.black.opacity(highlighted ? 0.18 : 0.10), radius: 1, x: 0, y: 1.5)
    }
}

private struct KeycapChordView: View {
    let symbols: [String]
    let highlighted: Bool

    var body: some View {
        HStack(spacing: 5) {
            ForEach(Array(symbols.enumerated()), id: \.offset) { index, symbol in
                KeycapBadge(label: symbol, highlighted: highlighted)
                if index < symbols.count - 1 {
                    Text("+")
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(.tertiary)
                }
            }
        }
    }
}

// MARK: - Transient Settings UI State (avoids SwiftUIMacros plugin dependency on CLT)

@MainActor
public final class SettingsTransientState: ObservableObject, CustomDebugStringConvertible {
    @Published public var languageSearchQuery: String = ""
    @Published public var draftAPIKey: String = ""

    public init() {}

    public func clearSensitiveDraft() {
        draftAPIKey = ""
    }

    public nonisolated var debugDescription: String {
        "SettingsTransientState(draftAPIKey: <redacted>)"
    }
}

// MARK: - Root Settings Window

public struct SettingsRootView: View {
    @ObservedObject private var model: AppModel
    @ObservedObject private var uiState: SettingsTransientState

    public init(model: AppModel, uiState: SettingsTransientState = SettingsTransientState()) {
        self.model = model
        self.uiState = uiState
    }

    public var body: some View {
        NavigationSplitView {
            SidebarView(model: model)
                .navigationSplitViewColumnWidth(min: 200, ideal: 218, max: 245)
        } detail: {
            VStack(spacing: 0) {
                BannerStrip(model: model)
                ScrollView {
                    VStack(alignment: .leading, spacing: 20) {
                        switch model.selectedSection {
                        case .overview:
                            OverviewSectionView(model: model)
                        case .audioAndLanguage:
                            AudioLanguageSectionView(model: model, uiState: uiState)
                        case .apiKey:
                            APIKeySectionView(model: model, uiState: uiState)
                        case .permissionsAndDevices:
                            PermissionsDevicesSectionView(model: model)
                        }
                    }
                    .padding(.horizontal, 26)
                    .padding(.top, 22)
                    .padding(.bottom, 28)
                    .frame(maxWidth: 680, alignment: .leading)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Color(nsColor: .windowBackgroundColor))
        }
        .navigationSplitViewStyle(.balanced)
        .frame(minWidth: 720, minHeight: 500)
    }
}

private struct SidebarView: View {
    @ObservedObject var model: AppModel

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            // Brand header
            HStack(spacing: 10) {
                ZStack {
                    RoundedRectangle(cornerRadius: 9, style: .continuous)
                        .fill(
                            LinearGradient(
                                colors: [SonloPalette.accent, SonloPalette.accent.opacity(0.75)],
                                startPoint: .topLeading,
                                endPoint: .bottomTrailing
                            )
                        )
                        .frame(width: 32, height: 32)
                    Image(systemName: "waveform")
                        .font(.system(size: 15, weight: .bold))
                        .foregroundStyle(.white)
                }
                VStack(alignment: .leading, spacing: 1) {
                    Text("Sonlo")
                        .font(.system(size: 15, weight: .semibold))
                    Text("实时同传虚拟麦克风")
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.horizontal, 14)
            .padding(.top, 14)
            .padding(.bottom, 16)

            // Navigation items
            VStack(spacing: 3) {
                ForEach(SettingsSection.allCases) { section in
                    let isSelected = model.selectedSection == section
                    Button {
                        model.selectedSection = section
                    } label: {
                        HStack(spacing: 9) {
                            Image(systemName: section.symbolName)
                                .font(.system(size: 13.5, weight: .medium))
                                .foregroundStyle(isSelected ? SonloPalette.accent : .secondary)
                                .frame(width: 18)
                            Text(section.title)
                                .font(.system(size: 13, weight: isSelected ? .semibold : .regular))
                                .foregroundStyle(isSelected ? .primary : .secondary)
                            Spacer()
                            if let dotColor = attentionDotColor(for: section) {
                                Circle()
                                    .fill(dotColor)
                                    .frame(width: 6, height: 6)
                            }
                        }
                        .padding(.horizontal, 10)
                        .padding(.vertical, 8)
                        .background(
                            RoundedRectangle(cornerRadius: 8, style: .continuous)
                                .fill(isSelected ? SonloPalette.accent.opacity(0.13) : Color.clear)
                        )
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 10)

            Spacer()

            Divider()
                .padding(.horizontal, 12)

            // Live status footer
            HStack(spacing: 8) {
                Circle()
                    .fill(SonloPalette.statusColor(for: model.transportState))
                    .frame(width: 8, height: 8)
                VStack(alignment: .leading, spacing: 1) {
                    Text(model.statusLabel)
                        .font(.system(size: 12, weight: .medium))
                        .lineLimit(1)
                    Text("目标语言：\(model.targetLanguage)")
                        .font(.system(size: 10.5, design: .monospaced))
                        .foregroundStyle(.secondary)
                }
                Spacer()
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
        }
        .background(.ultraThinMaterial)
    }

    private func attentionDotColor(for section: SettingsSection) -> Color? {
        switch section {
        case .overview, .audioAndLanguage:
            return nil
        case .apiKey:
            return model.hasAPIKey ? nil : SonloPalette.warnAmber
        case .permissionsAndDevices:
            if model.microphonePermission != .authorized {
                return SonloPalette.warnAmber
            }
            if let snapshot = model.deviceSnapshot, !snapshot.virtualMicReady {
                return SonloPalette.warnAmber
            }
            return nil
        }
    }
}

private struct BannerStrip: View {
    @ObservedObject var model: AppModel

    var body: some View {
        if let error = model.lastErrorMessage, !error.isEmpty {
            banner(text: error, icon: "exclamationmark.triangle.fill", color: SonloPalette.errorRed)
        } else if let degraded = model.connectionDegradedMessage, !degraded.isEmpty {
            banner(text: degraded, icon: "wifi.exclamationmark", color: SonloPalette.warnAmber)
        } else if let notice = model.lastNoticeMessage, !notice.isEmpty {
            banner(text: notice, icon: "checkmark.circle.fill", color: SonloPalette.liveGreen)
        }
    }

    private func banner(text: String, icon: String, color: Color) -> some View {
        HStack(spacing: 9) {
            Image(systemName: icon)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(color)
            Text(text)
                .font(.system(size: 12.5))
                .foregroundStyle(.primary)
                .fixedSize(horizontal: false, vertical: true)
            Spacer()
            Button {
                model.clearBannerMessages()
            } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 10.5, weight: .semibold))
                    .foregroundStyle(.secondary)
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 9)
        .background(color.opacity(0.11))
        .overlay(alignment: .bottom) {
            Divider()
        }
    }
}

// MARK: - Section 1: Overview

private struct OverviewSectionView: View {
    @ObservedObject var model: AppModel

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            VStack(alignment: .leading, spacing: 4) {
                Text("总览")
                    .font(.system(size: 22, weight: .bold))
                Text("启动会话后，在任意会议软件中按住快捷键即可将您的语音实时翻译并输出到 Sonlo 虚拟麦克风。")
                    .font(.system(size: 12.5))
                    .foregroundStyle(.secondary)
            }

            // Hero session card
            HStack(spacing: 16) {
                ZStack {
                    Circle()
                        .fill(SonloPalette.statusColor(for: model.transportState).opacity(0.16))
                        .frame(width: 50, height: 50)
                    Image(systemName: model.transportState.isLiveSpeaking ? "waveform.badge.mic" : "waveform")
                        .font(.system(size: 21, weight: .semibold))
                        .foregroundStyle(SonloPalette.statusColor(for: model.transportState))
                }

                VStack(alignment: .leading, spacing: 5) {
                    HStack(spacing: 8) {
                        Text(model.statusLabel)
                            .font(.system(size: 16, weight: .semibold))
                        StatusPill(
                            text: LanguageCatalog.displayName(for: model.targetLanguage),
                            color: SonloPalette.accent
                        )
                    }
                    HStack(spacing: 10) {
                        if let route = model.activeRouteSummary {
                            Label(route, systemImage: "dot.radiowaves.left.and.right")
                                .font(.system(size: 11.5))
                                .foregroundStyle(.secondary)
                        } else {
                            Text(model.isSessionRunning ? "正在建立 Gemini Live 会话…" : "默认保持静默待机，不占用麦克风")
                                .font(.system(size: 12))
                                .foregroundStyle(.secondary)
                        }
                        if model.turnsCompleted > 0 {
                            Text("已完成 \(model.turnsCompleted) 轮")
                                .font(.system(size: 11.5, design: .monospaced))
                                .foregroundStyle(.secondary)
                        }
                    }
                }

                Spacer()

                Button {
                    model.toggleSession()
                } label: {
                    Label(
                        model.isSessionRunning ? "停止会话" : "启动会话",
                        systemImage: model.isSessionRunning ? "stop.fill" : "play.fill"
                    )
                    .font(.system(size: 13, weight: .semibold))
                    .padding(.horizontal, 14)
                    .padding(.vertical, 8)
                }
                .buttonStyle(.borderedProminent)
                .tint(model.isSessionRunning ? SonloPalette.errorRed : SonloPalette.accent)
            }
            .padding(16)
            .background(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .fill(Color(nsColor: .controlBackgroundColor).opacity(0.92))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .strokeBorder(
                        model.isSessionRunning
                            ? SonloPalette.statusColor(for: model.transportState).opacity(0.35)
                            : Color.primary.opacity(0.08),
                        lineWidth: 1
                    )
            )

            // Hold-to-talk shortcut & keycaps card
            SettingsCard(
                title: "按住说话快捷键",
                subtitle: "全局热键通过 macOS Carbon 注册，按下开始翻译，松开自动静音。"
            ) {
                SettingsRow(
                    icon: "command",
                    iconColor: model.isPTTPressed ? SonloPalette.liveGreen : SonloPalette.accent,
                    title: "当前触发键位",
                    subtitle: model.hotkeyRegistered
                        ? (model.isPTTPressed ? "正在按住说话…" : "全局热键已注册，按住即可发言")
                        : "热键注册失败，请切换为其他组合键"
                ) {
                    KeycapChordView(
                        symbols: model.hotkeyPreset.keycapSymbols,
                        highlighted: model.isPTTPressed
                    )
                }

                Divider().padding(.leading, 56)

                SettingsRow(
                    icon: "keyboard",
                    iconColor: .secondary,
                    title: "切换热键组合",
                    subtitle: "选择不易与其他应用冲突的按住说话快捷键"
                ) {
                    Picker("", selection: Binding(
                        get: { model.hotkeyPreset },
                        set: { model.setHotkeyPreset($0) }
                    )) {
                        ForEach(HotkeyPreset.allCases) { preset in
                            Text(preset.displayName).tag(preset)
                        }
                    }
                    .labelsHidden()
                    .frame(width: 190)
                }
            }

            // Quick config & readiness summary
            SettingsCard(title: "快速配置与就绪状态") {
                SettingsRow(
                    icon: "globe",
                    iconColor: SonloPalette.accent,
                    title: "目标翻译语言",
                    subtitle: "会议对方听到的目标语音语言（默认英语 en）"
                ) {
                    Picker("", selection: Binding(
                        get: { model.targetLanguage },
                        set: { model.setTargetLanguage($0) }
                    )) {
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
                    .labelsHidden()
                    .frame(width: 190)
                }

                Divider().padding(.leading, 56)

                SettingsRow(
                    icon: "key.fill",
                    iconColor: model.hasAPIKey ? SonloPalette.liveGreen : SonloPalette.warnAmber,
                    title: "Gemini API 密钥",
                    subtitle: model.hasAPIKey ? "已安全保存在系统钥匙串" : "尚未配置，点击前往设置"
                ) {
                    Button {
                        model.selectedSection = .apiKey
                    } label: {
                        StatusPill(
                            text: model.hasAPIKey ? "已配置" : "去配置",
                            color: model.hasAPIKey ? SonloPalette.liveGreen : SonloPalette.warnAmber
                        )
                    }
                    .buttonStyle(.plain)
                }

                Divider().padding(.leading, 56)

                SettingsRow(
                    icon: "mic.fill",
                    iconColor: model.microphonePermission == .authorized ? SonloPalette.liveGreen : SonloPalette.warnAmber,
                    title: "麦克风访问权限",
                    subtitle: "当前状态：\(model.microphonePermission.chineseLabel)"
                ) {
                    Button {
                        model.selectedSection = .permissionsAndDevices
                    } label: {
                        StatusPill(
                            text: model.microphonePermission.chineseLabel,
                            color: model.microphonePermission == .authorized ? SonloPalette.liveGreen : SonloPalette.warnAmber
                        )
                    }
                    .buttonStyle(.plain)
                }

                Divider().padding(.leading, 56)

                SettingsRow(
                    icon: "waveform.path.ecg",
                    iconColor: model.virtualMicReady ? SonloPalette.liveGreen : SonloPalette.warnAmber,
                    title: "Sonlo 虚拟麦克风",
                    subtitle: virtualMicSummaryText
                ) {
                    Button {
                        model.selectedSection = .permissionsAndDevices
                    } label: {
                        StatusPill(
                            text: virtualMicPillText,
                            color: model.virtualMicReady ? SonloPalette.liveGreen : SonloPalette.warnAmber
                        )
                    }
                    .buttonStyle(.plain)
                }
            }

            if model.transcript.hasContent {
                SettingsCard(title: "最近一次实时字幕") {
                    VStack(alignment: .leading, spacing: 8) {
                        if !model.transcript.inputText.isEmpty {
                            Text("原声：\(model.transcript.inputText)")
                                .font(.system(size: 12.5))
                                .foregroundStyle(.secondary)
                        }
                        if !model.transcript.outputText.isEmpty {
                            Text(model.transcript.outputText)
                                .font(.system(size: 14, weight: .medium))
                                .foregroundStyle(.primary)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(14)
                }
            }
        }
    }

    private var virtualMicSummaryText: String {
        guard let snapshot = model.deviceSnapshot else {
            return "尚未检测设备，可在「权限与设备」中刷新"
        }
        return snapshot.virtualMicReady
            ? "已就绪，可在 Zoom / Meet / Teams 中选择 Sonlo Virtual Mic"
            : "未检测到驱动，请前往「权限与设备」查看恢复指引"
    }

    private var virtualMicPillText: String {
        guard let snapshot = model.deviceSnapshot else { return "待检测" }
        return snapshot.virtualMicReady ? "已就绪" : "未就绪"
    }
}

// MARK: - Section 2: Audio & Language

private struct AudioLanguageSectionView: View {
    @ObservedObject var model: AppModel
    @ObservedObject var uiState: SettingsTransientState

    private var filteredLanguages: [SupportedLanguage] {
        let query = uiState.languageSearchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return LanguageCatalog.all }
        return LanguageCatalog.all.filter { lang in
            lang.code.localizedCaseInsensitiveContains(query)
                || lang.englishName.localizedCaseInsensitiveContains(query)
                || (lang.chineseName?.localizedCaseInsensitiveContains(query) ?? false)
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            VStack(alignment: .leading, spacing: 4) {
                Text("音频与语言")
                    .font(.system(size: 22, weight: .bold))
                Text("配置目标翻译语言、物理拾音麦克风与本地扬声器监听选项。")
                    .font(.system(size: 12.5))
                    .foregroundStyle(.secondary)
            }

            // Input mic & speaker monitor
            SettingsCard(title: "拾音与监听") {
                SettingsRow(
                    icon: "mic.fill",
                    iconColor: SonloPalette.accent,
                    title: "物理麦克风",
                    subtitle: model.deviceSnapshot?.defaultMicLoopback == true
                        ? "警告：当前系统默认输入是虚拟环回设备，请显式指定物理麦克风"
                        : "选择用于采集您原声的物理输入设备"
                ) {
                    HStack(spacing: 8) {
                        Picker("", selection: Binding<String>(
                            get: { model.selectedInputDeviceName ?? "" },
                            set: { model.setSelectedInputDevice($0.isEmpty ? nil : $0) }
                        )) {
                            Text("跟随系统默认麦克风").tag("")
                            ForEach(model.physicalMics) { mic in
                                Text(mic.isDefault ? "\(mic.name)（系统默认）" : mic.name)
                                    .tag(mic.name)
                            }
                            if let selected = model.selectedInputDeviceName,
                               !model.physicalMics.contains(where: { $0.name == selected })
                            {
                                Text("\(selected)（离线）").tag(selected)
                            }
                        }
                        .labelsHidden()
                        .frame(width: 210)

                        Button {
                            Task { await model.refreshDevices() }
                        } label: {
                            if model.isRefreshingDevices {
                                ProgressView()
                                    .controlSize(.small)
                            } else {
                                Image(systemName: "arrow.clockwise")
                            }
                        }
                        .help("刷新本地物理麦克风与虚拟麦克风状态")
                    }
                }

                Divider().padding(.leading, 56)

                SettingsRow(
                    icon: "speaker.wave.2.fill",
                    iconColor: model.monitorSpeakers ? SonloPalette.liveGreen : .secondary,
                    title: "扬声器监听",
                    subtitle: "在本地播放翻译后的语音（建议佩戴耳机开启；外放时将依赖系统回声消除）"
                ) {
                    Toggle("", isOn: Binding(
                        get: { model.monitorSpeakers },
                        set: { model.setMonitorSpeakers($0) }
                    ))
                    .toggleStyle(.switch)
                    .labelsHidden()
                }

                if let snapshot = model.deviceSnapshot {
                    Divider().padding(.leading, 56)
                    SettingsRow(
                        icon: "headphones",
                        iconColor: .secondary,
                        title: "当前输出路由与回声消除",
                        subtitle: snapshot.aecCapability.chineseLabel
                    ) {
                        Text(snapshot.outputRoute.chineseLabel)
                            .font(.system(size: 12, weight: .medium))
                            .foregroundStyle(.secondary)
                    }
                }
            }

            // Full BCP-47 language selector
            SettingsCard(
                title: "目标语言（支持 \(LanguageCatalog.all.count) 种 BCP-47 语言）",
                subtitle: "当前选择：\(LanguageCatalog.displayName(for: model.targetLanguage))"
            ) {
                VStack(spacing: 0) {
                    HStack(spacing: 8) {
                        Image(systemName: "magnifyingglass")
                            .foregroundStyle(.secondary)
                        TextField("搜索语言名称或代码（如 en、zh-CN、ja、日语）", text: $uiState.languageSearchQuery)
                            .textFieldStyle(.plain)
                        if !uiState.languageSearchQuery.isEmpty {
                            Button {
                                uiState.languageSearchQuery = ""
                            } label: {
                                Image(systemName: "xmark.circle.fill")
                                    .foregroundStyle(.secondary)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 10)

                    Divider()

                    ScrollView {
                        LazyVStack(spacing: 0) {
                            ForEach(filteredLanguages) { lang in
                                let isSelected = lang.code == model.targetLanguage
                                Button {
                                    model.setTargetLanguage(lang.code)
                                } label: {
                                    HStack {
                                        VStack(alignment: .leading, spacing: 2) {
                                            Text(lang.chineseName ?? lang.englishName)
                                                .font(.system(size: 13, weight: isSelected ? .semibold : .regular))
                                                .foregroundStyle(.primary)
                                            Text(lang.detailSubtitle)
                                                .font(.system(size: 11, design: .monospaced))
                                                .foregroundStyle(.secondary)
                                        }
                                        Spacer()
                                        if isSelected {
                                            Image(systemName: "checkmark.circle.fill")
                                                .foregroundStyle(SonloPalette.accent)
                                        }
                                    }
                                    .padding(.horizontal, 14)
                                    .padding(.vertical, 8)
                                    .background(isSelected ? SonloPalette.accent.opacity(0.08) : Color.clear)
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                Divider().padding(.leading, 14)
                            }
                        }
                    }
                    .frame(height: 220)
                }
            }
        }
    }
}

// MARK: - Section 3: Gemini API Key

private struct APIKeySectionView: View {
    @ObservedObject var model: AppModel
    @ObservedObject var uiState: SettingsTransientState

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            VStack(alignment: .leading, spacing: 4) {
                Text("接口与密钥")
                    .font(.system(size: 22, weight: .bold))
                Text("Sonlo 使用 Gemini Live 默认实时语音翻译管线，密钥仅加密保存在 macOS 系统钥匙串中。")
                    .font(.system(size: 12.5))
                    .foregroundStyle(.secondary)
            }

            SettingsCard(title: "Gemini API 密钥管理") {
                SettingsRow(
                    icon: "lock.shield.fill",
                    iconColor: model.hasAPIKey ? SonloPalette.liveGreen : SonloPalette.warnAmber,
                    title: "钥匙串存储状态",
                    subtitle: model.hasAPIKey
                        ? "已保存密钥。为保护隐私，界面不会明文回显已保存的密钥。"
                        : "尚未在系统钥匙串中保存 Gemini API 密钥。"
                ) {
                    StatusPill(
                        text: model.hasAPIKey ? "已保存在钥匙串" : "未配置",
                        color: model.hasAPIKey ? SonloPalette.liveGreen : SonloPalette.warnAmber
                    )
                }

                Divider().padding(.leading, 56)

                VStack(alignment: .leading, spacing: 10) {
                    Text(model.hasAPIKey ? "更新密钥" : "输入 Gemini API 密钥")
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(.secondary)

                    SecureField("粘贴以 AIza 开头的 Gemini API Key", text: $uiState.draftAPIKey)
                        .textFieldStyle(.roundedBorder)

                    HStack(spacing: 10) {
                        Button("保存到钥匙串") {
                            let toSave = uiState.draftAPIKey
                            model.saveAPIKey(toSave)
                            if model.hasAPIKey {
                                uiState.clearSensitiveDraft()
                            }
                        }
                        .buttonStyle(.borderedProminent)
                        .tint(SonloPalette.accent)
                        .disabled(uiState.draftAPIKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)

                        Button("删除已存密钥", role: .destructive) {
                            uiState.clearSensitiveDraft()
                            model.deleteAPIKey()
                        }
                        .buttonStyle(.bordered)
                        .disabled(!model.hasAPIKey)

                        Spacer()
                    }
                }
                .padding(14)
            }

            SettingsCard(title: "隐私与安全说明") {
                SettingsRow(
                    icon: "checkmark.seal",
                    iconColor: .secondary,
                    title: "不写入偏好配置文件",
                    subtitle: "API 密钥仅保存在本机 macOS Keychain，启动会话时通过标准输入管道传给本地 sonlo-engine 进程，绝不写入 UserDefaults 或日志。"
                ) {
                    EmptyView()
                }
            }
        }
    }
}

// MARK: - Section 4: Permissions & Virtual Mic

private struct PermissionsDevicesSectionView: View {
    @ObservedObject var model: AppModel

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            VStack(alignment: .leading, spacing: 4) {
                Text("权限与设备")
                    .font(.system(size: 22, weight: .bold))
                Text("检查麦克风授权与 Sonlo 虚拟麦克风驱动状态；应用静默启动时不会主动弹窗索要权限。")
                    .font(.system(size: 12.5))
                    .foregroundStyle(.secondary)
            }

            // Microphone permission
            SettingsCard(title: "系统权限") {
                SettingsRow(
                    icon: "mic.badge.plus",
                    iconColor: model.microphonePermission == .authorized ? SonloPalette.liveGreen : SonloPalette.warnAmber,
                    title: "麦克风权限",
                    subtitle: permissionDescription
                ) {
                    HStack(spacing: 8) {
                        StatusPill(
                            text: model.microphonePermission.chineseLabel,
                            color: model.microphonePermission == .authorized ? SonloPalette.liveGreen : SonloPalette.warnAmber
                        )

                        if model.microphonePermission == .notDetermined {
                            Button("请求权限") {
                                Task { await model.requestMicrophonePermission() }
                            }
                            .buttonStyle(.borderedProminent)
                            .tint(SonloPalette.accent)
                        } else if model.microphonePermission != .authorized {
                            Button("打开系统设置") {
                                model.openMicrophoneSystemSettings()
                            }
                            .buttonStyle(.bordered)
                        }

                        Button {
                            model.refreshPermissionStatus()
                        } label: {
                            Image(systemName: "arrow.clockwise")
                        }
                        .help("重新读取系统麦克风授权状态")
                    }
                }
            }

            // Virtual Mic readiness & recovery
            SettingsCard(
                title: "Sonlo 虚拟麦克风就绪状态",
                subtitle: "独立 GPL-3.0 音频驱动（drivers/macos-blackhole），用于将翻译后的音频送入会议软件。"
            ) {
                SettingsRow(
                    icon: "waveform.path.ecg",
                    iconColor: model.virtualMicReady ? SonloPalette.liveGreen : SonloPalette.warnAmber,
                    title: "Sonlo Virtual Mic",
                    subtitle: virtualMicStatusDetail
                ) {
                    HStack(spacing: 8) {
                        StatusPill(
                            text: model.deviceSnapshot == nil ? "待检测" : (model.virtualMicReady ? "已就绪" : "未就绪"),
                            color: model.virtualMicReady ? SonloPalette.liveGreen : SonloPalette.warnAmber
                        )

                        Button {
                            Task { await model.refreshDevices() }
                        } label: {
                            if model.isRefreshingDevices {
                                ProgressView().controlSize(.small)
                            } else {
                                Text("刷新检测")
                            }
                        }
                        .buttonStyle(.bordered)
                    }
                }

                Divider().padding(.leading, 56)

                SettingsRow(
                    icon: "slider.horizontal.3",
                    iconColor: .secondary,
                    title: "排查与恢复工具",
                    subtitle: "在「音频 MIDI 设置」中确认存在 2 声道 Sonlo Virtual Mic 设备"
                ) {
                    Button("打开音频 MIDI 设置") {
                        model.openAudioMIDISetup()
                    }
                    .buttonStyle(.bordered)
                }

                if model.deviceSnapshot != nil && !model.virtualMicReady {
                    Divider().padding(.leading, 56)
                    VStack(alignment: .leading, spacing: 6) {
                        Text("驱动恢复步骤")
                            .font(.system(size: 12.5, weight: .semibold))
                        Text("1. 在项目根目录执行 drivers/macos-blackhole/install-transaction.sh 重新安装 SonloVirtualMic.driver。")
                            .font(.system(size: 11.5))
                            .foregroundStyle(.secondary)
                        Text("2. 安装脚本会自动重启 coreaudiod 音频守护进程；完成后点击上方「刷新检测」。")
                            .font(.system(size: 11.5))
                            .foregroundStyle(.secondary)
                        Text("3. 就绪后，在 Zoom / Google Meet / Teams 的麦克风选项中选择「Sonlo Virtual Mic」。")
                            .font(.system(size: 11.5))
                            .foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(14)
                    .background(SonloPalette.warnAmber.opacity(0.08))
                }
            }
        }
    }

    private var permissionDescription: String {
        switch model.microphonePermission {
        case .authorized:
            return "已获得系统授权，仅在您主动启动会话并按住热键时拾音。"
        case .notDetermined:
            return "尚未请求麦克风权限。点击「请求权限」以弹出系统授权确认框。"
        case .denied:
            return "麦克风访问已被拒绝，请前往「系统设置 → 隐私与安全性 → 麦克风」勾选 Sonlo。"
        case .restricted:
            return "当前账户受家长控制或 MDM 策略限制，无法启用麦克风。"
        }
    }

    private var virtualMicStatusDetail: String {
        guard let snapshot = model.deviceSnapshot else {
            return "点击「刷新检测」通过本地 sonlo-engine 扫描物理麦克风与虚拟麦克风状态。"
        }
        if snapshot.virtualMicReady {
            return "驱动运行正常 · 检测到 \(snapshot.physicalMics.count) 个物理麦克风 · \(snapshot.outputRoute.chineseLabel)"
        }
        return "未检测到可用的 Sonlo Virtual Mic 驱动，请按下方步骤安装或恢复后重新检测。"
    }
}

// MARK: - Minimal Floating HUD

public struct FloatingHUDView: View {
    @ObservedObject private var model: AppModel

    public init(model: AppModel) {
        self.model = model
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            // Compact status header
            HStack(spacing: 8) {
                Circle()
                    .fill(SonloPalette.statusColor(for: model.transportState))
                    .frame(width: 8, height: 8)

                Image(systemName: model.transportState.isLiveSpeaking ? "waveform.badge.mic" : "waveform")
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(SonloPalette.statusColor(for: model.transportState))

                Text(model.statusLabel)
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(.primary)
                    .lineLimit(1)

                Spacer(minLength: 6)

                Text(model.targetLanguage)
                    .font(.system(size: 10.5, weight: .semibold, design: .monospaced))
                    .foregroundStyle(SonloPalette.accent)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(
                        Capsule(style: .continuous)
                            .fill(SonloPalette.accent.opacity(0.14))
                    )
            }

            // Live transcript or compact keycap hint
            if model.transcript.hasContent {
                VStack(alignment: .leading, spacing: 4) {
                    if !model.transcript.inputText.isEmpty {
                        Text(model.transcript.inputText)
                            .font(.system(size: 11.5))
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                    }
                    if !model.transcript.outputText.isEmpty {
                        Text(model.transcript.outputText)
                            .font(.system(size: 13.5, weight: .medium))
                            .foregroundStyle(.primary)
                            .lineLimit(3)
                    }
                }
            } else {
                HStack(spacing: 6) {
                    Text("按住")
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                    Text(model.hotkeyPreset.compactHint)
                        .font(.system(size: 11, weight: .semibold, design: .rounded))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(
                            RoundedRectangle(cornerRadius: 5, style: .continuous)
                                .fill(Color.primary.opacity(0.08))
                        )
                    Text("开始实时翻译")
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                }
            }

            if let degraded = model.connectionDegradedMessage, !degraded.isEmpty {
                HStack(spacing: 5) {
                    Image(systemName: "wifi.exclamationmark")
                        .font(.system(size: 10.5))
                        .foregroundStyle(SonloPalette.warnAmber)
                    Text(degraded)
                        .font(.system(size: 11))
                        .foregroundStyle(SonloPalette.warnAmber)
                        .lineLimit(1)
                }
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 11)
        .frame(width: 368, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .fill(.ultraThinMaterial)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .strokeBorder(
                    model.transportState.isLiveSpeaking
                        ? SonloPalette.liveGreen.opacity(0.45)
                        : Color.primary.opacity(0.14),
                    lineWidth: 1
                )
        )
        .padding(6)
    }
}
