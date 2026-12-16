import SwiftUI

struct PersonalVoiceRecordingSheet: View {
    let model: AppModel
    @Binding var isPresented: Bool
    @State private var consent = false
    @State private var taskID = ""
    @State private var extracting = false
    @State private var error: String?
    @Environment(\.scenePhase) private var scenePhase

    private var recorder: PersonalVoiceRecorder { model.personalVoiceRecorder }
    private var busy: Bool { model.isSessionRunning || model.isPreparingVoice }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("录制我的音色").font(.headline)
            Text("请在安静环境中独自自然朗读 20–30 秒。音色特征在本机提取并加密保存，原始录音随后删除。")
                .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            Toggle("我确认此声音属于我本人，或已获得明确授权用于本地个人音色转换", isOn: $consent)
                .toggleStyle(.checkbox).fixedSize(horizontal: false, vertical: true)
                .disabled(recorder.isRecording || extracting)
                .settingsControlLabel("确认声音授权")
            if model.microphonePermission != .authorized {
                Button("授权麦克风") {
                    if model.microphonePermission == .notDetermined {
                        Task { await model.requestMicrophonePermission() }
                    } else {
                        model.openMicrophoneSystemSettings()
                    }
                }
                .settingsControlLabel("授权麦克风")
            }
            ProgressView(value: recorder.duration, total: 30) {
                Text("\(recorder.duration, format: .number.precision(.fractionLength(1))) / 30.0 秒")
                    .monospacedDigit()
            }
            if extracting {
                ProgressView("正在本地提取音色特征…").controlSize(.small)
            } else if let error {
                Text(error).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                Button("取消") {
                    model.cancelPersonalVoiceRecording()
                    isPresented = false
                }
                .keyboardShortcut(.cancelAction)
                .settingsControlLabel("取消录制")
                Spacer()
                if recorder.isRecording {
                    Button("停止并提取") { finish() }
                        .disabled(!recorder.canFinish || busy)
                        .settingsControlLabel("停止录制并提取音色")
                } else {
                    let title = error == nil ? "开始录制" : "重新录制"
                    Button(title) { start() }
                        .disabled(!consent || model.microphonePermission != .authorized || busy || extracting)
                        .settingsControlLabel(title)
                }
            }
        }
        .padding(24)
        .frame(width: 440)
        .onAppear { model.refreshPermissionStatus() }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active { model.refreshPermissionStatus() }
        }
        .onChange(of: busy) { _, running in if running { isPresented = false } }
        .onChange(of: recorder.isRecording) { _, recording in
            guard !recording else { return }
            if let code = recorder.errorCode {
                error = SessionFailureMapper.chineseMessage(forSafeCode: code)
            } else if recorder.duration >= 20 {
                extracting = true
            }
        }
        .task(id: extracting) {
            guard extracting, !Task.isCancelled else { return }
            let saved = await model.extractRecordedPersonalVoice(taskID: taskID, consentConfirmed: consent)
            guard !Task.isCancelled else { return }
            recorder.cancel()
            extracting = false
            if saved { isPresented = false }
            else { error = model.lastErrorMessage ?? SessionFailureMapper.chineseMessage(forSafeCode: "cancelled") }
        }
        .onDisappear { model.cancelPersonalVoiceRecording() }
    }

    private func start() {
        guard consent, !busy, model.microphonePermission == .authorized else { return }
        error = nil
        taskID = "record-" + UUID().uuidString
        do { try recorder.start(taskID: taskID, consentConfirmed: consent) }
        catch { self.error = SessionFailureMapper.chineseMessage(forSafeCode: "invalid_recording") }
    }

    private func finish() {
        do { try recorder.finish() }
        catch EngineTransportError.personalVoiceFailed(let code) {
            error = SessionFailureMapper.chineseMessage(forSafeCode: code)
        } catch {
            self.error = SessionFailureMapper.chineseMessage(forSafeCode: "invalid_recording")
        }
    }
}
