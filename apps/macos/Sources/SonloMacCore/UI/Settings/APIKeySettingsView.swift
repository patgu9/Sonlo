import SwiftUI

struct APIKeySettingsView: View {
    let model: AppModel
    let openEditor: (TranslationModel) -> Void

    var body: some View {
        Form {
            Section {
                ForEach(TranslationModel.allCases, id: \.self) { option in
                    modelRow(option)
                }
                HStack {
                    VStack(alignment: .leading, spacing: 3) {
                        Text("Google API 密钥").fontWeight(.medium).settingsControlLabel("Google API 密钥")
                        Text(model.hasAPIKey ? "已存入钥匙串" : "未配置")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    Menu("管理") {
                        Button(model.hasAPIKey ? "替换密钥…" : "添加密钥…") { openEditor(.livePrompt) }
                        if model.hasAPIKey {
                            Button("删除已存密钥", role: .destructive, action: model.deleteAPIKey)
                        }
                    }
                    .fixedSize()
                    .settingsControlLabel("管理 Google API 密钥")
                }
            } header: {
                Text("实时翻译")
            } footer: {
                Text("两个模型共用一个密钥。关闭默认模型前，请先将另一个模型设为默认。")
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .fixedSize(horizontal: false, vertical: true)
            }

            Section("隐私与计费") {
                Text("密钥仅保存在本机系统钥匙串中，不会显示在界面上或写入偏好设置和日志。仅在按住快捷键说话时向 Google 发送语音。Google 可能按 API 用量收费。")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func modelRow(_ option: TranslationModel) -> some View {
        let enabled = model.enabledModels.contains(option)
        let isDefault = model.defaultModel == option
        return HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 3) {
                Text(option.title).fontWeight(.medium).settingsControlLabel(option.title)
                Text("Google").font(.footnote).foregroundStyle(.secondary)
            }
            .fixedSize(horizontal: true, vertical: false)
            Spacer()
            Group {
                if isDefault {
                    Label("默认", systemImage: "checkmark").foregroundStyle(.secondary)
                } else if enabled {
                    Button("设为默认") { model.setDefaultModel(option) }
                        .disabled(model.isPTTPressed)
                        .accessibilityLabel("将 \(option.title) 设为默认")
                }
            }
            .frame(width: 90)
            Toggle("启用 \(option.title)", isOn: Binding(
                get: { model.enabledModels.contains(option) },
                set: { value in
                    if value && !model.hasAPIKey {
                        openEditor(option)
                    } else {
                        model.setModelEnabled(option, enabled: value)
                    }
                }
            ))
            .labelsHidden()
            .settingsControlLabel("启用 \(option.title)")
            .disabled(isDefault)
        }
    }
}

struct APIKeyEditorView: View {
    @Bindable var uiState: SettingsTransientState
    let save: () -> Void
    let cancel: () -> Void
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Google API 密钥").font(.headline)
            SecureField("粘贴 Gemini API 密钥", text: $uiState.draftAPIKey)
                .textFieldStyle(.roundedBorder)
                .focused($focused)
            if let error = uiState.saveError {
                Text(error)
                    .font(.footnote)
                    .foregroundStyle(.red)
            }
            Spacer()
            HStack {
                Spacer()
                Button("取消", action: cancel)
                    .keyboardShortcut(.cancelAction)
                Button("保存到钥匙串", action: save)
                    .keyboardShortcut(.defaultAction)
                    .disabled(!uiState.canSaveDraft)
            }
        }
        .padding(20)
        .frame(width: 420, height: 190)
        .onAppear { focused = true }
    }
}
