import SwiftUI

struct GeneralSettingsView: View {
    @Bindable var model: AppModel
    @State private var isShowingLanguagePicker = false

    var body: some View {
        Form {
            Section {
                Picker("按住说话快捷键", selection: $model.hotkeyPresetBinding) {
                    ForEach(HotkeyPreset.allCases) { preset in
                        Text(preset.displayName).tag(preset)
                    }
                }

                LabeledContent("当前按键组合") {
                    KeycapChordView(
                        symbols: model.hotkeyPreset.keycapSymbols,
                        highlighted: model.isPTTPressed
                    )
                }

                if !model.hotkeyRegistered {
                    Label(
                        "当前快捷键可能与其他应用冲突，请换一组组合键以启用按住说话。",
                        systemImage: "exclamationmark.triangle.fill"
                    )
                    .font(.footnote)
                    .foregroundStyle(.orange)
                }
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
        .formStyle(.grouped)
        .sheet(isPresented: $isShowingLanguagePicker) {
            LanguagePickerSheetView(model: model)
        }
    }

    private func openLanguagePicker() {
        isShowingLanguagePicker = true
    }
}
