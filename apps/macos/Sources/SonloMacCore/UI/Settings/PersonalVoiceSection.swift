import SwiftUI

struct PersonalVoiceSection: View {
    let model: AppModel
    private var state: PersonalVoiceState { model.personalVoice }
    private var selected: Bool {
        if case .personal = model.selectedVoiceSource { return true }
        return false
    }

    private var status: String? {
        if state.runtimeFault != nil { return "故障" }
        switch state.status {
        case .idle: return nil
        case .selected: return "已选择"
        case .preparing: return "准备中"
        case .ready: return "已就绪"
        case .fault: return "故障"
        }
    }

    var body: some View {
        Section("我的音色") {
            if let status {
                LabeledContent("状态") { Text(status).foregroundStyle(.secondary) }
            }
            if let fault = state.runtimeFault { recovery(fault) }
            if case .fault(let fault) = state.status, fault != state.runtimeFault { recovery(fault) }
            if let code = state.catalogError {
                Text(SessionFailureMapper.chineseMessage(forSafeCode: code)).foregroundStyle(.red)
                Button("重新读取音色") { Task { await model.refreshProfiles() } }
            }
            if state.profiles.isEmpty {
                Text("让译文听起来像你本人。录制 20–30 秒单人语音，仅在本机处理。")
                    .font(.footnote).foregroundStyle(.secondary)
            }
            if model.isSessionRunning || model.isPreparingVoice {
                Text("停止会话后可录制或试听我的音色。").foregroundStyle(.secondary)
            } else {
                let title = state.profiles.isEmpty ? "录制我的音色" : "录制新音色"
                Button(title) { Task { await model.perform(.record) } }
                    .settingsControlLabel(title).disabled(model.voiceAudioBusy)
            }
            if !state.profiles.isEmpty {
                Text("使用我的音色时，翻译由 Gemini Live 完成，备用模型暂停使用。")
                    .font(.footnote).foregroundStyle(.secondary)
            }
            ForEach(state.snapshot?.rows ?? []) { row in
                profileRow(row).id(row.id)
            }
            if selected {
                Picker("转换档位", selection: Binding(
                    get: { model.personalVoiceTier }, set: { model.setPersonalVoiceTier($0) }
                )) {
                    ForEach(PersonalVoiceStepTier.allCases, id: \.self) { Text($0.label).tag($0) }
                }
                .disabled(model.voiceChangesBlocked)
                .settingsControlLabel("转换档位")
            }
        }
        .sheet(isPresented: Binding(get: { state.step != nil }, set: {
            if !$0 { model.cancelPersonalVoiceRecording() }
        })) { PersonalVoiceRecordingSheet(model: model) }
    }

    private func profileRow(_ voice: NamedVoice) -> some View {
        let checked = model.selectedVoiceSource == .personal(profileID: voice.id, version: voice.summary.formatVersion)
        return HStack {
            Button { Task { await model.perform(.use(voice)) } } label: {
                HStack {
                    Image(systemName: "checkmark").foregroundStyle(Color.accentColor)
                        .opacity(checked ? 1 : 0).accessibilityHidden(true)
                    Text(voice.name).lineLimit(1).help(voice.name)
                    Spacer()
                }.contentShape(Rectangle())
            }
            .buttonStyle(.plain).disabled(model.voiceChangesBlocked)
            .settingsControlLabel(voice.name)
            .accessibilityAddTraits(checked ? .isSelected : [])
            .accessibilityValue(checked ? "已选择" : "未选择")
            if !model.isSessionRunning && !model.isPreparingVoice {
                Button("对比试听") { Task { await model.perform(.compare(voice)) } }
                    .settingsControlLabel("对比试听 " + voice.name).disabled(model.voiceAudioBusy).fixedSize()
            }
            Menu {
                Button("重命名") { model.editVoice(voice, as: .rename) }
                Button("删除", role: .destructive) { model.editVoice(voice, as: .delete) }
                    .disabled(model.deletionBlocked(voice.id))
            } label: { Image(systemName: "ellipsis") }
            .menuStyle(.borderlessButton).fixedSize().settingsControlLabel("更多 " + voice.name)
        }.buttonStyle(.borderless)
    }

    private func recovery(_ fault: PersonalVoiceFault) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(fault.message).fixedSize(horizontal: false, vertical: true)
            if case .runtimeMissing(let path) = fault.kind {
                Text(path).font(.system(.footnote, design: .monospaced)).lineLimit(2)
                    .truncationMode(.middle).textSelection(.enabled).help(path)
                HStack {
                    Button("复制路径") {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(path, forType: .string)
                    }.settingsControlLabel("复制路径")
                    Button("重新检查") { Task { await model.perform(.recheck) } }
                        .disabled(model.voiceChangesBlocked).settingsControlLabel("重新检查")
                }
            }
            HStack {
                switch fault.kind {
                case .runtimeMissing: EmptyView()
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
                if selected && fault.offersDefaultVoiceFallback {
                    Button("改用默认音色") { model.fallbackToDefaultVoice() }.settingsControlLabel("改用默认音色")
                }
            }.disabled(model.voiceChangesBlocked)
        }.buttonStyle(.borderless)
    }
}
