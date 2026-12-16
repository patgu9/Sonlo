import SwiftUI

struct PersonalVoiceRecordingSheet: View {
    let model: AppModel
    @State private var consent = false
    @Environment(\.scenePhase) private var scenePhase
    @FocusState private var naming: Bool
    private var state: PersonalVoiceState { model.personalVoice }
    private var recorder: PersonalVoiceRecorder { model.personalVoiceRecorder }
    private var submitting: Bool {
        if case .submitting = state.step { return true }
        return false
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            if let draft = state.draft {
                editor(draft)
            } else {
                recording
            }
        }
        .padding(22).frame(width: 448)
        .onAppear { if state.draft == nil { model.refreshPermissionStatus() } }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active && state.draft == nil { model.refreshPermissionStatus() }
        }
        .onChange(of: recorder.isRecording) { _, recording in
            guard !recording, case .capturing(let id) = state.step else { return }
            if let code = recorder.errorCode { state.step = .rejected(code) }
            else { submitRecording(id) }
        }
        .onExitCommand { model.cancelPersonalVoiceRecording() }
    }

    private var cancel: some View {
        Button("取消") { model.cancelPersonalVoiceRecording() }.keyboardShortcut(.cancelAction).settingsControlLabel("取消")
    }

    @ViewBuilder private var recording: some View {
        Text("录制我的音色").font(.headline)
        Text("请独自在安静的地方自然朗读。音色在本机加密保存，处理结束后删除原始录音。")
            .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        if case .awaitingCatalog = state.step {
            Text("音色已保存。请重新读取目录以继续对比。")
            Text(SessionFailureMapper.chineseMessage(forSafeCode: state.catalogError ?? "profile_failed"))
                .foregroundStyle(.red)
            HStack {
                cancel
                Spacer()
                Button("重新读取音色") { Task { await model.refreshProfiles() } }.disabled(model.voiceAudioBusy)
            }
        } else if case .extracting = state.step {
            ProgressView("正在本地提取音色特征…")
            cancel
        } else {
            Text("早上好，今天我们先看看上周的进展，再聊聊接下来的安排。周三下午，我会把新的设计发给大家。请你们先试一试，记下使用中遇到的问题。周五开会时，我们一起讨论，看看哪些地方还能再改进。")
                .fixedSize(horizontal: false, vertical: true).padding(10).background(.quaternary, in: RoundedRectangle(cornerRadius: 8))
            Toggle("我已确认这是本人的声音，或已获得明确授权。", isOn: $consent)
                .toggleStyle(.checkbox).disabled(recorder.isRecording).settingsControlLabel("确认声音授权")
            if model.microphonePermission != .authorized {
                Button("授权麦克风") {
                    if model.microphonePermission == .notDetermined {
                        Task { await model.requestMicrophonePermission() }
                    } else { model.openMicrophoneSystemSettings() }
                }
            }
            HStack {
                Text("\(recorder.duration, format: .number.precision(.fractionLength(1))) 秒").monospacedDigit()
                Spacer()
                Text("20 秒可完成 · 30 秒自动结束")
            }.font(.footnote)
            ProgressView(value: recorder.duration, total: 30)
                .overlay { GeometryReader { size in
                    Rectangle().frame(width: 1, height: 10).offset(x: size.size.width * 2 / 3)
                } }.accessibilityLabel("录制进度")
            if case .rejected(let code) = state.step {
                Text(SessionFailureMapper.chineseMessage(forSafeCode: code)).foregroundStyle(.red)
            }
            HStack {
                cancel
                Spacer()
                if recorder.isRecording {
                    Button("完成录制") {
                        guard case .capturing(let id) = state.step else { return }
                        do { try recorder.finish(); submitRecording(id) }
                        catch EngineTransportError.personalVoiceFailed(let code) { state.step = .rejected(code) }
                        catch { state.step = .rejected("invalid_recording") }
                    }.disabled(!recorder.canFinish || model.voiceAudioBusy)
                } else {
                    Button("开始录制") {
                        guard consent, !model.voiceAudioBusy, model.microphonePermission == .authorized else { return }
                        let id = "record-" + UUID().uuidString
                        do {
                            try recorder.start(taskID: id, consentConfirmed: consent)
                            state.step = .capturing(id)
                        } catch { state.step = .rejected("invalid_recording") }
                    }.disabled(!consent || model.microphonePermission != .authorized || model.voiceAudioBusy)
                }
            }
        }
    }

    private func submitRecording(_ id: String) {
        guard case .capturing(id) = state.step else { return }
        state.step = .extracting(id)
        Task {
            guard case .extracting(id) = state.step else { return }
            _ = await model.extractRecordedPersonalVoice(taskID: id, consentConfirmed: consent)
        }
    }

    @ViewBuilder private func editor(_ draft: ComparisonDraft) -> some View {
        let new = draft.editor == .new
        let deleting = draft.editor == .delete
        let comparing = new || draft.editor == .compare
        Text(deleting ? "删除个人音色？" : comparing ? "听听你的译音" : "重命名个人音色").font(.headline)
        if deleting {
            ScrollView { Text(draft.target.name).settingsControlLabel(draft.target.name).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading) }
                .frame(height: 70)
            Text("删除后需要重新录制。")
            if case .personal(let id, _) = model.selectedVoiceSource, id == draft.target.id {
                Text("下次启动会话时将使用默认音色。")
            }
        } else if new {
            let previous = "已在本机保存新音色。原选择仍是" + model.globalVoiceTitle
            Text(previous).lineLimit(1).help(previous).settingsControlLabel(previous)
            let saved = "当前保存的名称：" + draft.target.name
            Text(saved).lineLimit(1).help(saved).settingsControlLabel(saved)
        } else {
            Text(draft.target.name).lineLimit(1).help(draft.target.name)
        }
        if new || draft.editor == .rename {
            TextField("音色名称", text: Binding(get: { state.draft?.input ?? "" }, set: {
                guard state.draft?.input.utf8.elementsEqual($0.utf8) != true else { return }
                state.draft?.input = $0
                state.editorError = nil
            })).settingsControlLabel("音色名称").focused($naming).onAppear { naming = true }.disabled(submitting)
                .onChange(of: submitting) { _, busy in naming = !busy }
        }
        if let code = model.nameError ?? state.editorError {
            Text(SessionFailureMapper.chineseMessage(forSafeCode: code))
                .foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
        }
        if comparing {
            HStack {
                Picker("试听语种", selection: Binding(get: { draft.sample }, set: {
                    model.stopAllVoicePreviews(reason: .voiceSwitch)
                    state.draft?.sample = $0
                })) {
                    ForEach(PersonalVoicePreviewSample.allCases) { Text($0.label).tag($0) }
                }
                preview("转换前", .original(draft.sample))
                preview("转换后", .converted(profileID: draft.target.id, sample: draft.sample))
            }.disabled(model.voiceAudioBusy || submitting)
            Text("同一句内置样音，仅在耳机或扬声器播放。实际译音可能不同。")
                .font(.footnote).foregroundStyle(.secondary)
            if let error = model.personalVoicePlayer.errorMessage { Text(error).foregroundStyle(.red).settingsControlLabel(error) }
            Text("使用我的音色时，翻译由 Gemini Live 完成，备用模型暂停使用。")
                .font(.footnote).foregroundStyle(.secondary)
        }
        HStack {
            cancel
            Spacer()
            if submitting { ProgressView().controlSize(.small) }
            if deleting {
                Button("删除", role: .destructive) { save(.saveOnly) }
                    .settingsControlLabel("删除")
                    .disabled(submitting || model.deletionBlocked(draft.target.id))
            } else {
                if draft.editor != .compare {
                    Button(new ? "仅保存" : "保存") { save(.saveOnly) }
                        .settingsControlLabel(new ? "仅保存" : "保存")
                        .disabled(submitting || model.nameError != nil)
                }
                if comparing {
                    Button("使用此音色") { save(.use) }.buttonStyle(.borderedProminent)
                        .settingsControlLabel("使用此音色")
                        .disabled(submitting || model.nameError != nil || model.voiceChangesBlocked)
                }
            }
        }
    }

    private func save(_ choice: SaveChoice) { Task { await model.finishComparison(choice) } }

    private func preview(_ label: String, _ mode: PersonalVoicePreviewMode) -> some View {
        let playing = state.preview == mode && model.personalVoicePlayer.active
        return Button { model.togglePersonalVoicePreview(mode) } label: {
            Label(label, systemImage: playing ? "stop.fill" : "play.fill")
        }.settingsControlLabel((playing ? "停止" : "试听") + label)
    }
}
