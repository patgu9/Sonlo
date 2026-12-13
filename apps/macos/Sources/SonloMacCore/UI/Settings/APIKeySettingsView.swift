import SwiftUI

struct APIKeySettingsView: View {
    let model: AppModel
    let openEditor: () -> Void

    var body: some View {
        Form {
            Section {
                HStack(spacing: 10) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Gemini Live").fontWeight(.medium)
                        Text("Google")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    Label(
                        model.hasAPIKey ? "已存入钥匙串" : "未配置",
                        systemImage: model.hasAPIKey ? "checkmark.circle.fill" : "exclamationmark.circle.fill"
                    )
                    .foregroundStyle(model.hasAPIKey ? .green : .orange)
                    Button(model.hasAPIKey ? "替换密钥…" : "添加密钥…", action: openEditor)
                }
                if model.hasAPIKey {
                    LabeledContent("API 密钥") {
                        Button("删除已存密钥", role: .destructive, action: model.deleteAPIKey)
                    }
                }
            } header: {
                Text("实时翻译")
            } footer: {
                Text("使用你自己的 Google API 密钥。密钥仅保存在本机系统钥匙串中，不会显示在界面上或写入偏好设置和日志。")
            }

            Section("隐私与计费") {
                Text("启动会话后，仅在按住快捷键说话时将语音发送至 Gemini Live 进行实时翻译。Google 可能按你的 API 用量收费。")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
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
