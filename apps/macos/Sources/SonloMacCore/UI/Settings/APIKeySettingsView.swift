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
            } header: {
                Text("实时翻译")
            } footer: {
                VStack(alignment: .leading, spacing: 4) {
                    Label(
                        model.hasAPIKey ? "Google API 密钥已存入钥匙串" : "未配置 Google API 密钥",
                        systemImage: model.hasAPIKey ? "checkmark.circle.fill" : "exclamationmark.circle.fill"
                    )
                    .foregroundStyle(model.hasAPIKey ? .green : .orange)
                    Text("两个模型共用一个密钥。要关闭默认模型，请先启用另一个模型并将其设为默认。")
                }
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
            Path { path in
                path.move(to: CGPoint(x: 14, y: 0))
                for point in [CGPoint(x: 28, y: 14), CGPoint(x: 14, y: 28),
                              CGPoint(x: 0, y: 14), CGPoint(x: 14, y: 0)] {
                    path.addQuadCurve(to: point, control: CGPoint(x: 14, y: 14))
                }
            }
            .fill(LinearGradient(colors: [.pink, .indigo, .blue], startPoint: .topLeading, endPoint: .bottomTrailing))
            .frame(width: 28, height: 28)
            .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                Text(option.title).fontWeight(.medium)
                HStack(spacing: 6) {
                    Text("Google").foregroundStyle(.secondary)
                    VoiceChooser(model: model, option: option)
                }
                .font(.footnote)
            }
            .fixedSize(horizontal: true, vertical: false)
            Spacer()
            if isDefault {
                Label("默认", systemImage: "checkmark").foregroundStyle(.secondary)
            } else if enabled {
                Button("设为默认") { model.setDefaultModel(option) }
                    .disabled(model.isPTTPressed)
                    .accessibilityLabel("将 \(option.title) 设为默认")
            }
            Menu {
                Button(model.hasAPIKey ? "替换 Google API 密钥…" : "添加 Google API 密钥…") {
                    openEditor(option)
                }
                if model.hasAPIKey {
                    Button("删除共享密钥", role: .destructive, action: model.deleteAPIKey)
                }
            } label: {
                Image(systemName: "gearshape")
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
            .accessibilityLabel("\(option.title) 共享 Google API 密钥设置")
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
