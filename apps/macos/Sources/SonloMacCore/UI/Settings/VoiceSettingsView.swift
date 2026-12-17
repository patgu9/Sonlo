import SwiftUI

struct VoiceSettingsView: View {
    let model: AppModel
    private var page: VoicePageState { model.voicePage }

    private var isPersonalSelected: Bool {
        if case .personal = model.selectedVoiceSource { return true }
        return false
    }

    @discardableResult
    func selectVoice(_ voice: GeminiVoice?) -> Bool {
        guard !model.voiceChangesBlocked else { return false }
        model.setVoice(voice)
        return true
    }

    var body: some View {
        ScrollViewReader { scroll in
            Form {
                currentStatusSection
                sourceSwitcherSection
                switch page.selectedTab {
                case .defaultVoice:
                    defaultVoiceSection
                case .personal:
                    PersonalVoiceSection(model: model)
                case .gemini:
                    geminiPresetsSection
                }
            }
            .onChange(of: model.personalVoice.focusID) { _, id in
                guard let id else { return }
                page.selectedTab = .personal
                scroll.scrollTo(id, anchor: .center)
                model.personalVoice.focusID = nil
            }
            .sheet(isPresented: Binding(
                get: { model.personalVoice.step != nil },
                set: { if !$0 { model.cancelPersonalVoiceRecording() } }
            )) {
                PersonalVoiceRecordingSheet(model: model)
            }
            .sheet(isPresented: Binding(
                get: { model.personalVoice.showInstallSheet },
                set: { model.personalVoice.showInstallSheet = $0 }
            )) {
                XvcInstallerSheet(model: model)
            }
            .confirmationDialog(
                "卸载本地 X-VC 组件？",
                isPresented: Binding(
                    get: { model.personalVoice.showUninstallConfirm },
                    set: { model.personalVoice.showUninstallConfirm = $0 }
                ),
                titleVisibility: .visible
            ) {
                Button("卸载并释放空间", role: .destructive) {
                    Task { _ = await model.uninstallXvcRuntime() }
                }
                Button("取消", role: .cancel) {}
            } message: {
                Text(uninstallMessage)
            }
        }
    }

    private var uninstallMessage: String {
        let sizeText = model.personalVoice.installedDiskBytes.map {
            String(format: "约 %.2f GB ", Double($0) / 1_000_000_000.0)
        } ?? ""
        let impact = isPersonalSelected
            ? "当前正在使用个人音色，卸载后将改回默认音色；已加密的个人音色档案会保留，重装后无需重录。"
            : "已加密的个人音色档案会保留在本地，重装组件后无需重新录制。"
        return "将删除外部 X-VC 运行目录与安装缓存并释放\(sizeText)磁盘空间。\(impact)"
    }

    private var currentStatusSection: some View {
        Section {
            if let name = model.preparingName {
                HStack(spacing: 8) {
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(spacing: 6) {
                            Text("正在准备「\(name)」…")
                                .fontWeight(.medium)
                                .lineLimit(1)
                                .help(name)
                            statusPill("准备中", tint: .orange)
                        }
                        Text("就绪后按住说话键即可发言。")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button("停止会话") { model.stopSession() }
                        .settingsControlLabel("停止会话")
                }
            }

            if let current = model.currentVoiceTitle {
                HStack(spacing: 8) {
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(spacing: 6) {
                            Text("本次会话")
                                .fontWeight(.medium)
                            statusPill(
                                model.activePersonalVoiceSessionFault == nil ? "已就绪" : "故障",
                                tint: model.activePersonalVoiceSessionFault == nil ? .green : .red
                            )
                        }
                        Text(current)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                            .help(current)
                    }
                    Spacer()
                    Button("停止会话") { model.stopSession() }
                        .settingsControlLabel("停止会话")
                }
                if model.showNextVoice {
                    LabeledContent("下次启动") {
                        Text(model.nextVoiceTitle)
                            .lineLimit(2)
                            .help(model.nextVoiceTitle)
                    }
                }
            }

            if model.preparingName == nil && model.currentVoiceTitle == nil {
                HStack(alignment: .center, spacing: 8) {
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(spacing: 6) {
                            Text("当前生效：\(model.effectiveVoiceName)")
                                .fontWeight(.medium)
                                .lineLimit(1)
                                .help(model.effectiveVoiceName)
                            statusPill(model.effectiveVoiceSourceLabel, tint: .accentColor)
                        }
                        Text("模型：\(model.effectiveModelSummary)")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                    }
                    Spacer()
                    Button("前往模型") { model.selectedSection = .apiKey }
                        .buttonStyle(.link)
                        .fixedSize()
                        .settingsControlLabel("前往模型")
                }
            } else {
                LabeledContent("翻译模型") {
                    HStack(spacing: 8) {
                        Text(model.activeSessionModelTitle)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                        Button("前往模型") { model.selectedSection = .apiKey }
                            .buttonStyle(.link)
                            .fixedSize()
                            .settingsControlLabel("前往模型")
                    }
                }
            }

            if let id = model.pendingMeetingAppID {
                HStack(spacing: 8) {
                    Text("单次会议覆盖：\(id) 的 \(model.nextVoiceTitle)（仅下次生效）")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                        .help(id + " · " + model.nextVoiceTitle)
                    Spacer()
                    Button("取消本次偏好") { model.selectMeetingApps([]) }
                        .buttonStyle(.borderless)
                        .fixedSize()
                        .disabled(model.voiceChangesBlocked)
                        .settingsControlLabel("取消本次偏好")
                }
            }

            if let fault = model.activePersonalVoiceSessionFault {
                LabeledContent("状态") {
                    statusPill("故障", tint: .red)
                }
                sessionFaultRow(fault)
            }
        }
    }

    private func sessionFaultRow(_ fault: PersonalVoiceFault) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(fault.message)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 8) {
                switch fault.kind {
                case .runtimeMissing:
                    if page.selectedTab != .personal {
                        Button("查看本地引擎") { page.selectedTab = .personal }
                            .settingsControlLabel("查看本地引擎")
                    }
                case .turnOverload:
                    if fault.offersSteadyTierSwitch && model.personalVoiceTier != .steady200 {
                        Button("切换至 200 ms 稳态档") { model.switchToSteadyTierAndRecover() }
                            .settingsControlLabel("切换至 200 ms 稳态档")
                    }
                default:
                    if fault.offersRetry {
                        Button(model.isSessionRunning ? "重启会话" : "重试") {
                            Task { await model.retryPersonalVoice(fault) }
                        }
                    }
                }
                if isPersonalSelected && fault.offersDefaultVoiceFallback {
                    Button("改用默认音色") { model.fallbackToDefaultVoice() }
                        .settingsControlLabel("改用默认音色")
                }
            }
            .buttonStyle(.borderless)
            .disabled(model.voiceChangesBlocked)
        }
    }

    private var sourceSwitcherSection: some View {
        let effectiveTab = VoiceSourceTab.forSelection(model.selectedVoiceSource)
        return Section {
            HStack(spacing: 4) {
                ForEach(VoiceSourceTab.allCases) { tab in
                    let isViewing = page.selectedTab == tab
                    let isEffective = effectiveTab == tab
                    Button {
                        page.selectedTab = tab
                    } label: {
                        HStack(spacing: 5) {
                            Text(tab.title)
                                .lineLimit(1)
                            if isEffective {
                                Circle()
                                    .fill(Color.accentColor)
                                    .frame(width: 6, height: 6)
                                    .accessibilityHidden(true)
                            }
                        }
                        .fontWeight(isViewing ? .semibold : .regular)
                        .foregroundStyle(isViewing ? .primary : .secondary)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 6)
                        .padding(.horizontal, 8)
                        .background(
                            RoundedRectangle(cornerRadius: 7)
                                .fill(isViewing ? Color(nsColor: .controlBackgroundColor) : Color.clear)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 7)
                                .strokeBorder(isViewing ? Color.primary.opacity(0.12) : Color.clear, lineWidth: 0.5)
                        )
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .settingsControlLabel("来源：\(tab.title)")
                    .accessibilityValue(isEffective ? "当前生效" : "")
                    .accessibilityAddTraits(isViewing ? .isSelected : [])
                }
            }
            .padding(3)
            .background(.quaternary.opacity(0.6), in: RoundedRectangle(cornerRadius: 9))
        }
    }

    private var defaultVoiceSection: some View {
        let selected = model.selectedVoiceSource == .defaultVoice
        return Section {
            HStack {
                Button {
                    selectVoice(nil)
                } label: {
                    HStack {
                        Image(systemName: "checkmark")
                            .foregroundStyle(Color.accentColor)
                            .opacity(selected ? 1 : 0)
                            .accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("默认音色")
                            Text("使用所选翻译模型的默认语音，无需本地模型组件。")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                        }
                        Spacer()
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(model.voiceChangesBlocked)
                .settingsControlLabel("默认音色")
                .accessibilityAddTraits(selected ? .isSelected : [])
                .accessibilityValue(selected ? "已选择" : "未选择")
            }
        } header: {
            Text("默认音色")
        } footer: {
            Text(model.isPTTPressed
                 ? "松开说话快捷键后可切换音色。"
                 : "音色在下次启动会话时生效。")
        }
    }

    private var geminiPresetsSection: some View {
        let filteredRows = VoiceListOrdering.geminiRows(
            catalog: page.entries,
            selected: model.selectedGeminiVoiceForCheckmark,
            query: page.searchQuery
        )
        let hasQuery = !page.searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return Section {
            if model.isPTTPressed {
                Text("松开说话快捷键后可试听或切换音色。")
                    .foregroundStyle(.secondary)
            } else if page.preview.failed {
                Text("试听失败，请再次点击试听。")
                    .foregroundStyle(.red)
            }

            if !page.entries.isEmpty {
                HStack(spacing: 6) {
                    Image(systemName: "magnifyingglass")
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                    TextField("搜索音色名称或风格…", text: Binding(
                        get: { page.searchQuery },
                        set: { page.searchQuery = $0 }
                    ))
                    .textFieldStyle(.plain)
                    .settingsControlLabel("搜索 Gemini 预设")
                    if !page.searchQuery.isEmpty {
                        Button {
                            page.searchQuery = ""
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.borderless)
                        .fixedSize()
                        .settingsControlLabel("清除搜索词")
                    }
                }
            }

            if filteredRows.isEmpty && hasQuery {
                HStack {
                    Text("未找到匹配的 Gemini 预设。")
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button("清空搜索") { page.searchQuery = "" }
                        .buttonStyle(.borderless)
                        .settingsControlLabel("清空搜索")
                }
            } else {
                ForEach(filteredRows) { row in
                    presetRow(row)
                }
            }

            switch page.state {
            case .loading:
                ProgressView("正在载入音色…").controlSize(.small)
            case .empty, .failed:
                LabeledContent(page.state == .empty ? "暂无可用音色" : "无法载入音色，请检查网络和密钥。") {
                    Button("重试") { page.retry(model) }
                        .settingsControlLabel("重试载入音色")
                }
            case .needsSetup:
                LabeledContent("添加 Google 密钥后可载入预设并开始翻译。") {
                    Button("前往模型") { model.selectedSection = .apiKey }
                        .settingsControlLabel("前往模型配置密钥")
                }
            case .idle, .loaded:
                EmptyView()
            }
        } header: {
            Text(page.entries.isEmpty ? "Gemini 预设" : "Gemini 预设（共 \(page.entries.count) 个）")
        } footer: {
            Text("音色在下次启动会话时生效。试听仅供参考，实际语音可能不同。")
        }
    }

    private func presetRow(_ row: VoiceListOrdering.Row) -> some View {
        HStack {
            Button {
                selectVoice(row.id)
            } label: {
                HStack {
                    Image(systemName: "checkmark")
                        .foregroundStyle(Color.accentColor)
                        .opacity(row.selected ? 1 : 0)
                        .accessibilityHidden(true)
                    Text(row.id?.name ?? "默认音色")
                        .fontWeight(row.selected ? .medium : .regular)
                    if !row.hint.isEmpty {
                        Text(row.hint)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(model.voiceChangesBlocked)
            .settingsControlLabel(row.id?.name ?? "默认音色")
            .accessibilityValue(row.hint)
            .accessibilityAddTraits(row.selected ? .isSelected : [])
            if let voice = row.id, case .loaded = page.state {
                previewButton(voice)
            }
        }
    }

    private func previewButton(_ voice: GeminiVoice) -> some View {
        let active = page.preview.active == voice
        return Button {
            page.toggle(voice, model: model)
        } label: {
            Label(active ? "停止" : "试听", systemImage: active ? "stop.fill" : "play.fill")
        }
        .buttonStyle(.borderless)
        .disabled(model.voiceChangesBlocked)
        .settingsControlLabel(active ? "停止试听 \(voice.name)" : "试听 \(voice.name)")
    }

    private func statusPill(_ title: String, tint: Color) -> some View {
        Text(title)
            .font(.caption)
            .fontWeight(.medium)
            .foregroundStyle(tint)
            .padding(.horizontal, 7)
            .padding(.vertical, 2)
            .background(tint.opacity(0.14), in: Capsule())
            .fixedSize()
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(title)
            .accessibilityValue(title)
    }
}
