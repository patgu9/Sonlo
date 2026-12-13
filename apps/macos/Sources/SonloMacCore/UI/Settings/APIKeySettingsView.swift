import SwiftUI

struct APIKeySettingsView: View {
    let model: AppModel
    @Bindable var uiState: SettingsTransientState

    private var canSaveDraft: Bool {
        !uiState.draftAPIKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        Form {
            Section {
                LabeledContent("钥匙串状态") {
                    Label(
                        model.hasAPIKey ? "已保存在钥匙串" : "未配置",
                        systemImage: model.hasAPIKey ? "lock.shield.fill" : "exclamationmark.triangle.fill"
                    )
                    .foregroundStyle(model.hasAPIKey ? .green : .orange)
                }

                SecureField(
                    model.hasAPIKey ? "输入新密钥以替换已存密钥" : "粘贴 Gemini API 密钥",
                    text: $uiState.draftAPIKey
                )

                HStack {
                    Button("保存到钥匙串", action: saveAPIKey)
                        .buttonStyle(.borderedProminent)
                        .disabled(!canSaveDraft)

                    Button("删除已存密钥", role: .destructive, action: deleteAPIKey)
                        .disabled(!model.hasAPIKey)
                }
            } header: {
                Text("Gemini API 密钥")
            } footer: {
                Text("密钥仅加密保存在本机 macOS 系统钥匙串中，界面不会显示已保存的密钥内容，也不会写入偏好设置或日志。")
            }

            Section {
                Text("启动翻译会话后，仅在按住快捷键说话时将语音发送至 Gemini Live 进行实时翻译。请求使用您自己的 API 密钥，可能产生相应的 API 费用。")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            } header: {
                Text("隐私与计费说明")
            }
        }
        .formStyle(.grouped)
    }

    private func saveAPIKey() {
        let draft = uiState.draftAPIKey
        model.saveAPIKey(draft)
        if model.hasAPIKey {
            uiState.clearSensitiveDraft()
        }
    }

    private func deleteAPIKey() {
        uiState.clearSensitiveDraft()
        model.deleteAPIKey()
    }
}
