import SwiftUI

struct PersonalVoiceSection: View {
    let model: AppModel
    @State private var showingRecorder = false
    @State private var sample = PersonalVoicePreviewSample.en

    private var state: PersonalVoiceState { model.personalVoice }
    private var held: Bool { model.isPTTPressed || model.hotkeyHeld }
    private var busy: Bool { model.isSessionRunning || model.isPreparingVoice || held }

    private var status: String {
        switch state.status {
        case .idle: "未选择"
        case .selected: "已选择"
        case .preparing: "准备中"
        case .ready: "已就绪"
        case .fault: "故障"
        }
    }

    var body: some View {
        Section("我的音色") {
            LabeledContent("状态") {
                if case .preparing = state.status { ProgressView().controlSize(.small) }
                Text(status).foregroundStyle(.secondary)
            }
            if case .fault(let fault) = state.status { recovery(fault) }
            Picker("转换延迟档位", selection: Binding(
                get: { model.personalVoiceTier }, set: { model.setPersonalVoiceTier($0) }
            )) {
                ForEach(PersonalVoiceStepTier.allCases, id: \.self) { Text($0.label).tag($0) }
            }
            .disabled(held)
            .settingsControlLabel("转换延迟档位")
            ForEach(state.profiles) { profileRow($0) }
            HStack {
                if state.profiles.isEmpty {
                    Text("录制 20–30 秒单人语音，仅在本机处理。")
                        .font(.footnote).foregroundStyle(.secondary)
                    Spacer()
                }
                let title = state.profiles.isEmpty ? "录制我的音色" : "录制新音色"
                Button(title) {
                    model.stopAllVoicePreviews(reason: .voiceSwitch)
                    showingRecorder = true
                }
                .settingsControlLabel(title)
                .disabled(busy)
            }
            if let profile = state.profiles.first(where: { $0.id == model.personalVoiceProfileID }) ?? state.profiles.first {
                comparison(profile)
            }
            if let error = model.personalVoicePlayer.errorMessage {
                Text(error).font(.footnote).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }
        }
        .sheet(isPresented: $showingRecorder) {
            PersonalVoiceRecordingSheet(model: model, isPresented: $showingRecorder)
        }
    }

    private func profileRow(_ profile: PersonalVoiceProfileSummary) -> some View {
        let selected = model.selectedVoiceSource == .personal(profileID: profile.id, version: profile.formatVersion)
        let name = "我的音色 \(profile.id.prefix(6))"
        return HStack {
            Button {
                model.selectPersonalVoice(profileID: profile.id, version: profile.formatVersion)
            } label: {
                HStack {
                    Image(systemName: "checkmark").foregroundStyle(Color.accentColor)
                        .opacity(selected ? 1 : 0).accessibilityHidden(true)
                    Text(name)
                    Text("版本 \(profile.formatVersion)").font(.footnote).foregroundStyle(.secondary)
                    Spacer()
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(held)
            .accessibilityAddTraits(selected ? .isSelected : [])
            .settingsControlLabel(name)
            Button("删除", role: .destructive) {
                Task { await model.deletePersonalVoice(profileID: profile.id) }
            }
            .buttonStyle(.borderless)
            .disabled(model.deletionBlocked(profile.id))
            .settingsControlLabel("删除\(name)")
        }
    }

    private func comparison(_ profile: PersonalVoiceProfileSummary) -> some View {
        HStack {
            Picker("试听语种", selection: Binding(get: { sample }, set: {
                model.stopAllVoicePreviews(reason: .voiceSwitch)
                sample = $0
            })) {
                ForEach(PersonalVoicePreviewSample.allCases) { Text($0.label).tag($0) }
            }
            .settingsControlLabel("试听语种")
            Spacer()
            preview("试听原声", mode: .original(sample))
            preview("试听我的音色", mode: .converted(profileID: profile.id, sample: sample))
        }
        .disabled(busy)
    }

    private func preview(_ title: String, mode: PersonalVoicePreviewMode) -> some View {
        let active = state.preview == mode && model.personalVoicePlayer.active
        return Button(active ? "停止" : title) { model.togglePersonalVoicePreview(mode) }
            .buttonStyle(.borderless)
            .settingsControlLabel(active ? "停止" + title : title)
    }

    private func recovery(_ fault: PersonalVoiceFault) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(fault.message).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            if case .runtimeMissing(let dir) = fault.kind {
                Text(dir).font(.system(.footnote, design: .monospaced)).foregroundStyle(.secondary)
                    .lineLimit(2).truncationMode(.middle).textSelection(.enabled)
            }
            HStack(spacing: 12) {
                if fault.offersRetry {
                    Button("重试") {
                        if fault.kind == .extractionFailed { showingRecorder = true }
                        else { Task { await model.retryPersonalVoice(fault) } }
                    }
                    .disabled(fault.kind == .extractionFailed && busy)
                    .settingsControlLabel("重试个人音色")
                }
                if fault.offersSteadyTierSwitch {
                    Button("切换至 200 ms 稳态档") { model.switchToSteadyTierAndRecover() }
                        .settingsControlLabel("切换至 200 ms 稳态档")
                }
                if fault.offersDefaultVoiceFallback {
                    Button("改用默认音色") { model.fallbackToDefaultVoice() }
                        .settingsControlLabel("改用默认音色")
                }
            }
            .disabled(held)
            .buttonStyle(.borderless)
        }
    }
}
