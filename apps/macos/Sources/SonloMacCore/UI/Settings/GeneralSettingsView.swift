import SwiftUI

struct GeneralSettingsView: View {
    @Bindable var model: AppModel
    @State private var isShowingLanguagePicker = false

    var body: some View {
        Form {
            Section {
                LabeledContent("触发快捷键") {
                    HotkeyRecorderFieldView(model: model)
                }
                Picker("常用预设", selection: $model.hotkeyPresetBinding) {
                    ForEach(HotkeyPreset.allCases) { preset in
                        let suffix = model.presetConflicts[preset] == nil ? "" : "（可能冲突）"
                        Text(preset.displayName + suffix).tag(Optional(preset))
                    }
                    if model.hotkeyPreset == nil {
                        Text("自定义（\(model.hotkeyBinding.compactHint)）").tag(HotkeyPreset?.none)
                    }
                }
                hotkeyStatus.font(.footnote)
            } header: {
                Text("快捷键")
            } footer: {
                Text("在其他应用中按住快捷键说话即可实时翻译，松开自动静音。")
            }

            Section {
                LabeledContent("目标翻译语言") {
                    HStack(spacing: 10) {
                        Text(LanguageCatalog.displayName(for: model.targetLanguage))
                            .foregroundStyle(.secondary)
                        Button("选择语言…", action: openLanguagePicker)
                    }
                }
            } header: {
                Text("翻译语言")
            } footer: {
                Text("支持全部 \(LanguageCatalog.all.count) 种 BCP-47 语言；在待机状态下切换语言将自动应用到当前会话。")
            }

            Section {
                Toggle("待机时隐藏悬浮窗", isOn: $model.hideHUDWhenIdleBinding)
            } header: {
                Text("悬浮字幕窗")
            } footer: {
                Text("开启后，会话待机时不显示胶囊提示条；开始说话、收到字幕或网络不稳定时仍会自动显示。")
            }
        }
        .sheet(isPresented: $isShowingLanguagePicker) {
            LanguagePickerSheetView(model: model)
        }
    }

    @ViewBuilder
    private var hotkeyStatus: some View {
        switch model.hotkeyRecordingStatus {
        case .listening:
            Text("按 Esc 取消录制。").foregroundStyle(.secondary)
        case let .validationError(message):
            Text(message).foregroundStyle(.secondary)
        case let .blockingConflict(candidate, conflict):
            Label("\(candidate.compactHint) · \(conflict.message)", systemImage: "xmark.octagon.fill")
                .foregroundStyle(.red)
        case let .pendingWarningConfirmation(candidate, conflict):
            VStack(alignment: .leading) {
                Label("\(candidate.compactHint) · \(conflict.message)", systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(.orange)
                HStack {
                    Button("仍要使用", action: model.confirmPendingHotkeyWarning)
                    Button("重新录制", action: model.retryHotkeyRecording)
                }
            }
        case .idle:
            if !model.hotkeyRegistered || model.hotkeyConflict != nil {
                HStack {
                    Label(model.hotkeyConflict?.message ?? "快捷键尚未注册。", systemImage: "exclamationmark.triangle.fill")
                        .foregroundStyle(.orange)
                    Button("重新检测", action: model.recheckAndRebindHotkey)
                }
            } else {
                Label("快捷键可用，未检测到冲突", systemImage: "checkmark.circle.fill")
                    .foregroundStyle(.secondary)
            }
        }
    }

    private func openLanguagePicker() {
        isShowingLanguagePicker = true
    }
}
